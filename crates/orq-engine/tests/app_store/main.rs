mod events;
mod runs;
mod schema;

use orq_core::projection::{FramePayload, Run, RunEventFrame, Worker, WorkerRole, WorkerState};
use orq_engine::store::app::AppStore;
use orq_engine::store::paths::{DataRoot, PathEnv};
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;

const PROJECT: &str = r"C:\proyectos\demo";

struct Fixture {
    _dir: TempDir,
    root: DataRoot,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let env = PathEnv {
            data_dir: Some(dir.path().join("datos").into()),
            ..PathEnv::default()
        };
        let root = DataRoot::resolve(&env).unwrap();
        Self { _dir: dir, root }
    }

    fn store(&self) -> AppStore {
        AppStore::open(&self.root).unwrap()
    }
}

fn started_run(store: &mut AppStore) -> Run {
    let project = store.open_project(PROJECT).unwrap();
    run_of(store.create_run(project.id).unwrap())
}

fn run_of(frame: RunEventFrame) -> Run {
    match frame.payload {
        FramePayload::RunUpdated(run) => run,
        payload => panic!("run.updated esperado: {payload:?}"),
    }
}

fn worker(id: &str, state: WorkerState, report: Option<&str>) -> Worker {
    Worker {
        id: id.into(),
        parent_id: (id != "root").then(|| "root".into()),
        phase: None,
        role: Some(WorkerRole::Implementation),
        provider: "example".into(),
        model: Some("model-1".into()),
        effort: None,
        selection_reason: None,
        state,
        started_at: None,
        duration_ms: None,
        exit_code: None,
        assigned_files: vec!["src/example.rs".into()],
        report: report.map(Into::into),
    }
}

fn transcript(run_id: Uuid, kind: &str, content: Value) -> FramePayload {
    FramePayload::TranscriptUpserted(
        serde_json::from_value(json!({
            "id": format!("{kind}:1"), "runId": run_id, "agentId": "root", "parentAgentId": null,
            "role": "orchestrator", "provider": "claude", "model": null, "effort": null,
            "timestamp": "2026-12-02T18:00:00Z", "receivedAt": "2026-12-02T18:00:00Z",
            "timestampSource": "provider", "kind": kind, "content": content
        }))
        .unwrap(),
    )
}

fn message(run_id: Uuid, text: &str) -> FramePayload {
    transcript(
        run_id,
        "message",
        json!({"speaker": "assistant", "text": text, "provisional": false}),
    )
}

fn interaction(id: Uuid) -> FramePayload {
    serde_json::from_value(json!({
        "type": "interaction.opened",
        "data": {"kind": "permission", "id": id, "sourceAgentId": null,
                 "createdAt": "2026-12-02T18:00:00Z", "tool": "Bash",
                 "inputSummary": "npm test", "rememberRules": []}
    }))
    .unwrap()
}

fn seqs(frames: &[RunEventFrame]) -> Vec<u64> {
    frames.iter().map(|frame| frame.seq).collect()
}
