mod providers;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::future::Future;
use std::io::{self, ErrorKind};
use std::net::Ipv4Addr;
use std::sync::Arc;

use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{DefaultBodyLimit, Path};
use axum::{Json, Router};
use orq_engine::store::config::install_defaults;
use orq_engine::store::paths::{DataRoot, Overrides, PathEnv};
use orq_engine::store::portable;
use tokio::net::TcpListener;

use crate::auth::{self, Auth};
use crate::error::{ApiError, StartError};

const TEXT_BODY_LIMIT: usize = 1024 * 1024;

#[derive(Clone, Default)]
pub struct ServerOptions {
    pub port: u16,
    pub fall_back_to_free_port: bool,
    pub data_root: Option<DataRoot>,
}

pub struct BoundServer {
    listener: TcpListener,
    router: Router,
    port: u16,
    launch_url: String,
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

    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        axum::serve(self.listener, self.router)
            .with_graceful_shutdown(shutdown)
            .await
    }
}

pub(crate) type Shared = Arc<AppState>;
pub(crate) type JsonBody<T> = Result<Json<T>, JsonRejection>;
pub(crate) type PathParam<T> = Result<Path<T>, PathRejection>;

pub(crate) struct AppState {
    pub(crate) root: DataRoot,
    _server_lock: File,
}

pub async fn bind(options: ServerOptions) -> Result<BoundServer, StartError> {
    let data_root = options.data_root;
    let (root, server_lock) = tokio::task::spawn_blocking(move || {
        let root = match data_root {
            Some(root) => root,
            None => DataRoot::resolve(&PathEnv::current()).map_err(StartError::data)?,
        };
        let server_lock = prepare(&root)?;
        Ok::<_, StartError>((root, server_lock))
    })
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
        _server_lock: server_lock,
    });
    let api = providers::routes()
        .fallback(|| async { ApiError::not_found() })
        .layer(DefaultBodyLimit::max(TEXT_BODY_LIMIT))
        .with_state(state);
    Ok(BoundServer {
        listener,
        router: auth::router(api, auth),
        port,
        launch_url,
    })
}

fn prepare(root: &DataRoot) -> Result<File, StartError> {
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
    Ok(server_lock)
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ApiError::internal)?
}

pub(crate) fn body<T>(body: JsonBody<T>) -> Result<T, ApiError> {
    body.map(|Json(body)| body)
        .map_err(|rejection| ApiError::rejected_status(rejection.status()))
}

pub(crate) fn path<T>(path: PathParam<T>) -> Result<T, ApiError> {
    path.map(|Path(path)| path)
        .map_err(|_| ApiError::not_found())
}
