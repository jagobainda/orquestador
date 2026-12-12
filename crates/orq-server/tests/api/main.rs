mod providers;
mod startup;

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::header::{CONTENT_TYPE, HOST, LOCATION, ORIGIN};
use axum::http::request::Builder;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_server::{BoundServer, ServerOptions, StartError, bind};
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

const WAIT: Duration = Duration::from_secs(20);

struct App {
    dir: TempDir,
    _server: BoundServer,
    router: Router,
    port: u16,
    session: String,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn assert_error(&self, status: StatusCode, code: &str) {
        assert_eq!(
            self.status,
            status,
            "{}",
            String::from_utf8_lossy(&self.body)
        );
        assert_eq!(self.headers[CONTENT_TYPE], "application/json");
        let error = self.json();
        assert_eq!(error["error"]["code"], code);
        assert!(
            error["error"]["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty())
        );
    }
}

impl App {
    async fn new() -> Self {
        Self::open(tempfile::tempdir().unwrap()).await.unwrap()
    }

    async fn open(dir: TempDir) -> Result<Self, (TempDir, StartError)> {
        let server = match bind(options(dir.path())).await {
            Ok(server) => server,
            Err(error) => return Err((dir, error)),
        };
        let router = server.router();
        let port = server.port();
        let launch = server
            .launch_url()
            .strip_prefix(&format!("http://127.0.0.1:{port}"))
            .unwrap()
            .to_owned();
        let mut app = Self {
            dir,
            _server: server,
            router,
            port,
            session: String::new(),
        };
        let launched = app.get(&launch).await;
        assert_eq!(launched.status, StatusCode::SEE_OTHER);
        let location = launched.headers[LOCATION].to_str().unwrap();
        app.session = location.strip_prefix("/#session=").unwrap().to_owned();
        Ok(app)
    }

    fn close(self) -> TempDir {
        self.dir
    }

    fn data(&self) -> PathBuf {
        data_dir(self.dir.path())
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn request(&self, method: Method, uri: &str) -> Builder {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(HOST, format!("127.0.0.1:{}", self.port))
            .header(ORIGIN, self.origin())
            .header("X-Orq-Session", &self.session)
    }

    async fn send(&self, builder: Builder, body: impl Into<Body>) -> Reply {
        let response = self
            .router
            .clone()
            .oneshot(builder.body(body.into()).unwrap())
            .await
            .unwrap();
        Reply {
            status: response.status(),
            headers: response.headers().clone(),
            body: to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        }
    }

    async fn get(&self, uri: &str) -> Reply {
        self.send(self.request(Method::GET, uri), Body::empty())
            .await
    }
}

fn data_dir(base: &Path) -> PathBuf {
    base.join("datos")
}

fn data_root(base: &Path) -> DataRoot {
    DataRoot::resolve(&PathEnv {
        data_dir: Some(data_dir(base).into()),
        ..PathEnv::default()
    })
    .unwrap()
}

fn options(base: &Path) -> ServerOptions {
    ServerOptions {
        port: 0,
        fall_back_to_free_port: false,
        data_root: Some(data_root(base)),
    }
}
