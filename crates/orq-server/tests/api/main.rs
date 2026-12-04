mod data;
mod projects;
mod providers;
mod runs;
mod socket;
mod startup;

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::header::{CONTENT_TYPE, HOST, LOCATION, ORIGIN};
use axum::http::request::Builder;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_server::host::OrchestratorHost;
use orq_server::host::claude::ClaudeHost;
use orq_server::host::interactions::ClaudeInteractions;
use orq_server::{BoundServer, FolderPicker, ServerOptions, StartError, bind};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tower::ServiceExt;

const WAIT: Duration = Duration::from_secs(20);
const PROMPT: &str = "Revisa el plan.";
const MODEL: &str = "claude-opus-5-5";
const UNKNOWN_ID: &str = "99999999-9999-4999-8999-999999999999";
const FIRST_RESULT: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const SECOND_RESULT: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";

const INITIALIZE: &str = r#"expect "subtype":"initialize"
emit {"type":"control_response","response":{"subtype":"success","request_id":"{request_id}","response":{"claude_code_version":"2.1.334","commands":[{"name":"orquestador","description":"Coordina"}]}}}"#;

const FIRST_TURN: &str = r#"expect "type":"user"
emit {"type":"system","subtype":"init","session_id":"{session}","model":"haiku","permissionMode":"bypassPermissions","tools":["Task"]}
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"user","uuid":"{uuid}","isReplay":true,"message":{"role":"user","content":"<command-name>/orquestador</command-name>"},"parent_tool_use_id":null,"session_id":"{session}"}
emit {"type":"assistant","uuid":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb","message":{"model":"haiku","content":[{"type":"text","text":"Inicio el trabajo."}]},"parent_tool_use_id":null,"session_id":"{session}"}
emit {"type":"result","subtype":"success","is_error":false,"result":"Listo","uuid":"cccccccc-cccc-4ccc-8ccc-cccccccccccc","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;

const SECOND_TURN: &str = r#"expect "type":"user"
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}
emit {"type":"assistant","uuid":"dddddddd-dddd-4ddd-8ddd-dddddddddddd","message":{"model":"haiku","content":[{"type":"text","text":"Sigo con ello."}]},"parent_tool_use_id":null,"session_id":"{session}"}"#;

const PERMISSION: &str = r#"emit {"type":"system","subtype":"session_state_changed","state":"requires_action","session_id":"{session}"}
emit {"type":"control_request","request_id":"perm-1","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"echo ok > ok.txt"},"tool_use_id":"toolu_bash"}}
expect "perm-1"
emit {"type":"system","subtype":"session_state_changed","state":"running","session_id":"{session}"}"#;

const SECOND_END: &str = r#"emit {"type":"result","subtype":"success","is_error":false,"result":"Hecho","uuid":"eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee","session_id":"{session}"}
emit {"type":"system","subtype":"session_state_changed","state":"idle","session_id":"{session}"}"#;

const CLOSE: &str = "eof\nexit 0";

struct App {
    dir: TempDir,
    server: Option<BoundServer>,
    router: Router,
    port: u16,
    session: String,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

struct Serving {
    stop: oneshot::Sender<()>,
    served: JoinHandle<io::Result<()>>,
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

impl Serving {
    async fn stop(self) {
        self.stop.send(()).unwrap();
        tokio::time::timeout(WAIT, self.served)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

impl App {
    async fn new() -> Self {
        Self::open(tempfile::tempdir().unwrap(), None)
            .await
            .unwrap()
    }

    async fn open(
        dir: TempDir,
        folder_picker: Option<Arc<dyn FolderPicker>>,
    ) -> Result<Self, (TempDir, StartError)> {
        let options = options(dir.path(), folder_picker);
        Self::with_options(dir, options).await
    }

    async fn hosted(host: Arc<dyn OrchestratorHost>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let options = ServerOptions {
            host: Some(host),
            ..options(dir.path(), None)
        };
        Self::with_options(dir, options).await.unwrap()
    }

    async fn with_options(
        dir: TempDir,
        options: ServerOptions,
    ) -> Result<Self, (TempDir, StartError)> {
        let server = match bind(options).await {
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
            server: Some(server),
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

    fn serve(&mut self) -> Serving {
        let (stop, stopped) = oneshot::channel::<()>();
        let server = self.server.take().unwrap();
        let served = tokio::spawn(server.serve(async {
            let _ = stopped.await;
        }));
        Serving { stop, served }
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

    async fn json(&self, method: Method, uri: &str, body: Value) -> Reply {
        let builder = self
            .request(method, uri)
            .header(CONTENT_TYPE, "application/json");
        self.send(builder, body.to_string()).await
    }

    async fn post(&self, uri: &str, body: Value) -> Reply {
        self.json(Method::POST, uri, body).await
    }

    async fn post_empty(&self, uri: &str) -> Reply {
        self.send(self.request(Method::POST, uri), Body::empty())
            .await
    }

    async fn ticket(&self) -> String {
        let issued = self
            .send(
                self.request(Method::POST, "/api/v1/ws-tickets"),
                Body::empty(),
            )
            .await;
        assert_eq!(issued.status, StatusCode::OK);
        issued.json()["ticket"].as_str().unwrap().to_owned()
    }

    async fn project(&self, name: &str, script: &[&str]) -> (String, PathBuf) {
        let directory = self.dir.path().join(name);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("fake-claude.txt"), script.join("\n")).unwrap();
        let opened = self
            .post("/api/v1/projects", json!({"path": directory}))
            .await;
        assert_eq!(opened.status, StatusCode::OK);
        let id = opened.json()["project"]["id"].as_str().unwrap().to_owned();
        (id, directory)
    }

    async fn start(&self, project_id: &str) -> String {
        let started = self
            .post(
                "/api/v1/runs",
                json!({"projectId": project_id, "prompt": PROMPT, "model": MODEL}),
            )
            .await;
        assert_eq!(started.status, StatusCode::CREATED);
        started.json()["run"]["id"].as_str().unwrap().to_owned()
    }

    async fn active_runs(&self) -> Vec<Value> {
        let reply = self.get("/api/v1/active-runs").await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()["activeRuns"].as_array().unwrap().clone()
    }

    async fn active(&self, run_id: &str) -> Value {
        entry(&self.active_runs().await, run_id)
    }

    async fn until_listed(&self, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let deadline = Instant::now() + WAIT;
        loop {
            let listed = self.active_runs().await;
            if done(&listed) {
                return listed;
            }
            assert!(Instant::now() < deadline, "active runs stuck at {listed:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn until_active(&self, run_id: &str, done: impl Fn(&Value) -> bool) -> Value {
        let listed = self
            .until_listed(|listed| done(&entry(listed, run_id)))
            .await;
        entry(&listed, run_id)
    }

    async fn until_state(&self, run_id: &str, state: &str) -> Value {
        self.until_active(run_id, |active| active["state"] == state)
            .await
    }

    async fn settled(&self, run_id: &str, result_id: &str) -> Vec<Value> {
        let deadline = Instant::now() + WAIT;
        loop {
            let events = self.events(run_id).await;
            let reported = events.iter().any(|event| event["data"]["id"] == result_id);
            let idle = events
                .iter()
                .rev()
                .find(|event| event["type"] == "run.updated")
                .is_some_and(|event| event["data"]["state"] == "idle");
            if reported && idle {
                return events;
            }
            assert!(Instant::now() < deadline, "turn {result_id} did not settle");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn stop(&self, run_id: &str) {
        let stopped = self
            .post(
                &format!("/api/v1/runs/{run_id}/stop"),
                json!({"confirmed": true}),
            )
            .await;
        assert_eq!(stopped.status, StatusCode::ACCEPTED);
        assert_eq!(stopped.json(), json!({"state": "stopping"}));
        self.until_active(run_id, Value::is_null).await;
    }

    async fn events(&self, run_id: &str) -> Vec<Value> {
        let page = self
            .get(&format!("/api/v1/runs/{run_id}/events?after=0&limit=500"))
            .await;
        assert_eq!(page.status, StatusCode::OK);
        let page = page.json();
        assert_eq!(page["hasMore"], false);
        page["events"].as_array().unwrap().clone()
    }
}

fn entry(listed: &[Value], run_id: &str) -> Value {
    listed
        .iter()
        .find(|active| active["runId"] == run_id)
        .cloned()
        .unwrap_or(Value::Null)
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

fn options(base: &Path, folder_picker: Option<Arc<dyn FolderPicker>>) -> ServerOptions {
    ServerOptions {
        port: 0,
        fall_back_to_free_port: false,
        folder_picker,
        data_root: Some(data_root(base)),
        host: Some(Arc::new(ClaudeHost::new(
            fake_claude(),
            Box::new(|| Box::new(ClaudeInteractions::default())),
        ))),
    }
}

fn fake_claude() -> PathBuf {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("orq-api-fake");
        fs::create_dir_all(&dir).unwrap();
        let executable = dir.join(format!("claude{}", env::consts::EXE_SUFFIX));
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/host/fake_claude.rs");
        let status = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition", "2024", "-o"])
            .arg(&executable)
            .arg(source)
            .status()
            .unwrap();
        assert!(status.success());
        executable
    })
    .clone()
}

fn sequences(frames: &[Value]) -> Vec<u64> {
    frames
        .iter()
        .map(|frame| frame["seq"].as_u64().unwrap())
        .collect()
}

fn assert_contiguous(frames: &[Value], first: u64) {
    let expected: Vec<u64> = (first..first + frames.len() as u64).collect();
    assert_eq!(sequences(frames), expected);
}
