use std::future::Future;
use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router, middleware};
use orq_engine::providers::REGISTRY;
use serde::Serialize;
use tokio::net::TcpListener;

use crate::auth::{self, Auth};
use crate::error::ApiError;
use crate::{assets, ws};

pub trait FolderPicker: Send + Sync {
    fn pick_folder(&self) -> Option<PathBuf>;
}

#[derive(Clone, Default)]
pub struct ServerOptions {
    pub port: u16,
    pub folder_picker: Option<Arc<dyn FolderPicker>>,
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

    pub async fn serve(
        self,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        axum::serve(self.listener, self.router)
            .with_graceful_shutdown(shutdown)
            .await
    }
}

#[derive(Clone)]
struct ApiState {
    folder_picker: Option<Arc<dyn FolderPicker>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    native_folder_picker: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Provider {
    id: &'static str,
    name: &'static str,
    color: &'static str,
    icon: &'static str,
    enabled: bool,
    verification: &'static str,
    can_enable: bool,
    disabled_reason: Option<&'static str>,
    quotas: Vec<serde_json::Value>,
}

#[derive(Serialize)]
struct Providers {
    providers: Vec<Provider>,
}

pub async fn bind(options: ServerOptions) -> io::Result<BoundServer> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, options.port)).await?;
    let port = listener.local_addr()?.port();
    let (auth, launch_token) = Auth::new(port);
    let launch_url = auth.launch_url(&launch_token);
    let state = ApiState {
        folder_picker: options.folder_picker,
    };
    let api = Router::new()
        .route("/capabilities", get(capabilities))
        .route("/providers", get(providers))
        .merge(ws::routes())
        .fallback(|| async { ApiError::not_found() })
        .with_state(state);
    let router = Router::new()
        .nest("/api/v1", api)
        .fallback(assets::serve)
        .layer(middleware::from_fn_with_state(auth, auth::guard));
    Ok(BoundServer {
        listener,
        router,
        port,
        launch_url,
    })
}

async fn capabilities(State(state): State<ApiState>) -> Json<Capabilities> {
    Json(Capabilities {
        native_folder_picker: state.folder_picker.is_some(),
    })
}

async fn providers() -> Json<Providers> {
    let providers = REGISTRY
        .descriptors()
        .map(|descriptor| Provider {
            id: descriptor.id,
            name: descriptor.name,
            color: descriptor.color,
            icon: descriptor.icon,
            enabled: false,
            verification: "pendiente",
            can_enable: false,
            disabled_reason: Some("La configuración aún no está disponible."),
            quotas: Vec::new(),
        })
        .collect();
    Json(Providers { providers })
}
