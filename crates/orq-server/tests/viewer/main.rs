mod console;
mod lifecycle;
mod tailing;
mod tree;

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use orq_core::event::{Event, EventBody};
use orq_core::projection::{FramePayload, RunEventFrame, Worker};
use orq_engine::providers::{
    AdapterError, CommandOutput, CommandRequest, CommandRunner, Environment, ProcessSession,
    ProviderIo, REGISTRY, SessionRequest, SystemFiles, UreqLoopback,
};
use orq_engine::store::app::AppStore;
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_server::viewer::{self, Timeline, ViewerHandle, ViewerStart};
use serde_json::{Value, json};
use tempfile::TempDir;

const LAUNCH: &str = "66666666-6666-4666-8666-666666666666";
const SESSION: &str = "11111111-1111-4111-8111-111111111111";
const STARTED: &str = "2026-01-02T10:00:00Z";
const SETTLE: Duration = Duration::from_millis(1300);
const WAIT: Duration = Duration::from_secs(15);

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/viewer/fixtures")
        .join(path)
}

fn fixture_lines(path: &str) -> Vec<String> {
    fs::read_to_string(fixture(path))
        .unwrap()
        .lines()
        .map(|line| format!("{line}\n"))
        .collect()
}

fn uuid(suffix: u32) -> String {
    format!("aaaaaaaa-aaaa-4aaa-8aaa-{suffix:012}")
}

fn agent(launch: &str) -> String {
    format!("launch:{launch}")
}

fn with(base: &Value, fields: Value) -> Value {
    let mut merged = base.clone();
    for (key, value) in fields.as_object().unwrap() {
        merged[key] = value.clone();
    }
    merged
}

fn write_atomic(path: &Path, bytes: &[u8]) {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes).unwrap();
    fs::rename(&temporary, path).unwrap();
}

fn append(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

struct NoCommands;

impl CommandRunner for NoCommands {
    fn run(&self, _request: &CommandRequest) -> Result<CommandOutput, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn spawn(&self, _request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
        Err(AdapterError::Unsupported)
    }
}

struct Vendor(PathBuf);

impl Environment for Vendor {
    fn var(&self, name: &str) -> Option<String> {
        (name == "CLAUDE_CONFIG_DIR").then(|| self.0.to_str().unwrap().into())
    }

    fn home(&self) -> Option<PathBuf> {
        None
    }

    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

struct Fixture {
    dir: TempDir,
    timeline: Timeline,
    run_dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let env = PathEnv {
            data_dir: Some(dir.path().join("datos").into()),
            ..PathEnv::default()
        };
        let root = DataRoot::resolve(&env).unwrap();
        let mut store = AppStore::open(&root).unwrap();
        let project = store.open_project(r"C:\proyectos\demo").unwrap();
        let FramePayload::RunUpdated(run) = store.create_run(project.id).unwrap().payload else {
            panic!("run.updated esperado");
        };
        let run_dir = root.run_dir(run.id);
        fs::create_dir_all(run_dir.join("workers")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        Self {
            dir,
            timeline: Timeline::new(run.id, Arc::new(Mutex::new(store))),
            run_dir,
        }
    }

    fn start(&self) -> ViewerHandle {
        viewer::start(ViewerStart {
            timeline: self.timeline.clone(),
            run_dir: self.run_dir.clone(),
            registry: REGISTRY,
            io: ProviderIo {
                commands: Arc::new(NoCommands),
                http: Arc::new(UreqLoopback),
                files: Arc::new(SystemFiles),
                environment: Arc::new(Vendor(self.dir.path().join("claude"))),
            },
        })
        .unwrap()
    }

    fn claude_session(&self) {
        let relative = format!("projects/C--proyectos-demo/{SESSION}.jsonl");
        let target = self.dir.path().join("claude").join(&relative);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(fixture(&format!("claude/{relative}")), target).unwrap();
    }

    fn stdout(&self, launch: &str) -> PathBuf {
        self.dir
            .path()
            .join("logs")
            .join(format!("{launch}.stdout.log"))
    }

    fn stderr(&self, launch: &str) -> PathBuf {
        self.dir
            .path()
            .join("logs")
            .join(format!("{launch}.stderr.log"))
    }

    fn record(&self, launch: &str, integration: &str, provider: &str) -> Value {
        json!({
            "launchId": launch,
            "assignmentId": 7,
            "taskId": "T1",
            "provider": provider,
            "integration": integration,
            "model": "modelo-demo",
            "effort": "high",
            "role": "implementation",
            "selectionReason": "Calidad demostrada",
            "cwd": r"C:\proyectos\demo",
            "pid": 4242,
            "metaPath": self.dir.path().join("logs").join(format!("{launch}.meta.json")),
            "stdoutPath": self.stdout(launch),
            "stderrPath": self.stderr(launch),
            "reportPath": null,
            "sessionId": null,
            "state": "running",
            "startedAt": STARTED,
            "endedAt": null,
            "exitCode": null,
            "report": null,
        })
    }

    fn launch(&self, record: &Value) {
        let launch = record["launchId"].as_str().unwrap();
        write_atomic(
            &self.run_dir.join("workers").join(format!("{launch}.json")),
            record.to_string().as_bytes(),
        );
    }

    fn frames(&self) -> Vec<RunEventFrame> {
        self.timeline.replay().unwrap()
    }

    fn view(&self) -> View {
        View::of(&self.frames())
    }

    fn wait(&self, what: &str, done: impl Fn(&View) -> bool) -> View {
        let deadline = Instant::now() + WAIT;
        loop {
            let view = self.view();
            if done(&view) {
                return view;
            }
            assert!(Instant::now() < deadline, "{what}: {view:#?}");
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[derive(Debug, Default)]
struct View {
    workers: HashMap<String, Worker>,
    events: Vec<Event>,
    versions: HashMap<String, usize>,
}

impl View {
    fn of(frames: &[RunEventFrame]) -> Self {
        let mut view = Self::default();
        for frame in frames {
            match &frame.payload {
                FramePayload::WorkerUpserted(worker) => {
                    view.workers.insert(worker.id.clone(), worker.clone());
                }
                FramePayload::TranscriptUpserted(event) => {
                    *view.versions.entry(event.id.clone()).or_default() += 1;
                    match view.events.iter_mut().find(|known| known.id == event.id) {
                        Some(known) => *known = event.clone(),
                        None => view.events.push(event.clone()),
                    }
                }
                _ => {}
            }
        }
        view
    }

    fn event(&self, id: &str) -> Option<&Event> {
        self.events.iter().find(|event| event.id == id)
    }

    fn text(&self, id: &str) -> Option<&str> {
        match &self.event(id)?.body {
            EventBody::Message(message) => Some(&message.text),
            _ => None,
        }
    }

    fn parent(&self, worker: &str) -> Option<&str> {
        self.workers.get(worker)?.parent_id.as_deref()
    }

    fn assert_single_versions(&self) {
        for (id, versions) in &self.versions {
            assert_eq!(*versions, 1, "{id}");
        }
    }
}
