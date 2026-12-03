mod data;
mod projects;
mod providers;
mod runs;
mod session;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::future::Future;
use std::io::{self, ErrorKind};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::routing::get;
use axum::{Json, Router};
use orq_engine::store::app::AppStore;
use orq_engine::store::config::install_defaults;
use orq_engine::store::paths::{DataRoot, Overrides, PathEnv};
use orq_engine::store::portable;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::auth::{self, Auth};
use crate::error::{ApiError, StartError};
use crate::host::OrchestratorHost;
use crate::host::claude::ClaudeHost;
use crate::host::interactions::ClaudeInteractions;
use crate::ws;
use data::Preview;
use session::ActiveRun;

const TEXT_BODY_LIMIT: usize = 1024 * 1024;
const CLAUDE_EXECUTABLE: &str = "claude";

pub trait FolderPicker: Send + Sync {
    fn pick_folder(&self) -> Option<PathBuf>;
}

#[derive(Clone, Default)]
pub struct ServerOptions {
    pub port: u16,
    pub fall_back_to_free_port: bool,
    pub folder_picker: Option<Arc<dyn FolderPicker>>,
    pub data_root: Option<DataRoot>,
    pub host: Option<Arc<dyn OrchestratorHost>>,
}

pub struct BoundServer {
    listener: TcpListener,
    router: Router,
    port: u16,
    launch_url: String,
    state: Shared,
}

impl BoundServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn launch_url(&self) -> &str {
        &self.launch_url
    }

    pub fn router(&self) -> Router {
        self.router.clone()
    }

    pub fn activity(&self) -> ServerActivity {
        ServerActivity(Arc::clone(&self.state))
    }

    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        let served = axum::serve(self.listener, self.router)
            .with_graceful_shutdown(shutdown)
            .await;
        self.state.shutdown().await;
        served
    }
}

#[derive(Clone)]
pub struct ServerActivity(Shared);

impl ServerActivity {
    pub fn has_active_run(&self) -> bool {
        self.0.has_active_run()
    }
}

pub(crate) type Shared = Arc<AppState>;
pub(crate) type JsonBody<T> = Result<Json<T>, JsonRejection>;
pub(crate) type PathParam<T> = Result<Path<T>, PathRejection>;

pub(crate) struct AppState {
    pub(crate) root: DataRoot,
    pub(crate) store: Arc<Mutex<AppStore>>,
    host: Arc<dyn OrchestratorHost>,
    folder_picker: Option<Arc<dyn FolderPicker>>,
    active: Mutex<Vec<Arc<ActiveRun>>>,
    drivers: Mutex<JoinSet<()>>,
    import: Mutex<Option<Preview>>,
    _server_lock: File,
}

impl AppState {
    pub(crate) fn store(&self) -> MutexGuard<'_, AppStore> {
        locked(&self.store)
    }

    fn has_active_run(&self) -> bool {
        !locked(&self.active).is_empty()
    }

    pub(crate) fn active_runs(&self) -> Vec<Arc<ActiveRun>> {
        locked(&self.active).clone()
    }

    pub(crate) fn active_run(&self, run_id: Uuid) -> Option<Arc<ActiveRun>> {
        locked(&self.active)
            .iter()
            .find(|active| active.run_id == run_id)
            .cloned()
    }

    async fn shutdown(&self) {
        for active in self.active_runs() {
            let _ = session::request_stop(&active).await;
        }
        let mut drivers = std::mem::take(&mut *locked(&self.drivers));
        while drivers.join_next().await.is_some() {}
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Confirmation {
    confirmed: bool,
}

pub async fn bind(options: ServerOptions) -> Result<BoundServer, StartError> {
    let root = match options.data_root {
        Some(root) => root,
        None => DataRoot::resolve(&PathEnv::current()).map_err(StartError::data)?,
    };
    let prepared = root.clone();
    let (store, server_lock) = tokio::task::spawn_blocking(move || prepare(&prepared))
        .await
        .map_err(StartError::data)??;
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, options.port)).await {
        Err(error) if error.kind() == ErrorKind::AddrInUse && options.fall_back_to_free_port => {
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await
        }
        bound => bound,
    }
    .map_err(|_| StartError::Port(options.port))?;
    let port = listener
        .local_addr()
        .map_err(|_| StartError::Port(options.port))?
        .port();
    let (auth, launch_token) = Auth::new(port);
    let launch_url = auth.launch_url(&launch_token);
    let state = Arc::new(AppState {
        root,
        store: Arc::new(Mutex::new(store)),
        host: options.host.unwrap_or_else(|| {
            Arc::new(ClaudeHost::new(
                CLAUDE_EXECUTABLE,
                Box::new(|| Box::new(ClaudeInteractions::default())),
            ))
        }),
        folder_picker: options.folder_picker,
        active: Mutex::new(Vec::new()),
        drivers: Mutex::new(JoinSet::new()),
        import: Mutex::new(None),
        _server_lock: server_lock,
    });
    let api = Router::new()
        .route("/capabilities", get(capabilities))
        .merge(projects::routes())
        .merge(runs::routes())
        .merge(providers::routes())
        .merge(data::routes())
        .merge(ws::routes())
        .fallback(|| async { ApiError::not_found() })
        .layer(DefaultBodyLimit::max(TEXT_BODY_LIMIT))
        .with_state(Arc::clone(&state));
    Ok(BoundServer {
        listener,
        router: auth::router(api, auth),
        port,
        launch_url,
        state,
    })
}

fn prepare(root: &DataRoot) -> Result<(AppStore, File), StartError> {
    fs::create_dir_all(root.path()).map_err(StartError::data)?;
    let server_lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.server_lock())
        .map_err(StartError::data)?;
    match server_lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(StartError::Locked),
        Err(TryLockError::Error(error)) => return Err(StartError::data(error)),
    }
    let data_lock = root.lock_exclusive().map_err(StartError::data)?;
    portable::recover(&data_lock, root).map_err(StartError::data)?;
    install_defaults(&root.files(&Overrides::default())).map_err(StartError::data)?;
    drop(data_lock);
    let mut store = AppStore::open(root).map_err(StartError::data)?;
    store.recover_interrupted_runs().map_err(StartError::data)?;
    Ok((store, server_lock))
}

async fn capabilities(State(state): State<Shared>) -> Json<Value> {
    Json(json!({"nativeFolderPicker": state.folder_picker.is_some()}))
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ApiError::internal)?
}

pub(crate) fn body<T>(body: JsonBody<T>) -> Result<T, ApiError> {
    body.map(|Json(body)| body).map_err(ApiError::rejected)
}

pub(crate) fn path<T>(path: PathParam<T>) -> Result<T, ApiError> {
    path.map(|Path(path)| path)
        .map_err(|_| ApiError::not_found())
}

fn confirmed(request: JsonBody<Confirmation>) -> Result<(), ApiError> {
    if body(request)?.confirmed {
        Ok(())
    } else {
        Err(ApiError::invalid_request("Falta la confirmación."))
    }
}
