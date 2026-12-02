use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use orq_core::projection::{ROOT_AGENT_ID, Worker, WorkerRole, WorkerState};
use orq_engine::providers::{ObservedRun, TranscriptContext};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::tail::is_plain_file;

const FILE_LIMIT: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LaunchRecord {
    pub launch_id: Uuid,
    task_id: Option<String>,
    provider: String,
    pub integration: String,
    model: String,
    effort: Option<String>,
    role: WorkerRole,
    selection_reason: Option<String>,
    cwd: PathBuf,
    stdout_path: PathBuf,
    stderr_path: PathBuf,
    pub session_id: Option<String>,
    pub state: WorkerState,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    exit_code: Option<i64>,
    report: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct Plan {
    tasks: Vec<PlanTask>,
}

#[derive(Debug, Deserialize)]
struct PlanTask {
    id: String,
    phase: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

pub(super) const LAUNCH_PREFIX: &str = "launch:";

fn launch_agent(launch_id: Uuid) -> String {
    format!("{LAUNCH_PREFIX}{launch_id}")
}

impl LaunchRecord {
    pub fn worker(&self, plan: &Plan) -> Worker {
        let task = self
            .task_id
            .as_ref()
            .and_then(|id| plan.tasks.iter().find(|task| task.id == *id));
        Worker {
            id: launch_agent(self.launch_id),
            parent_id: Some(ROOT_AGENT_ID.into()),
            phase: task.and_then(|task| task.phase.clone()),
            role: Some(self.role),
            provider: self.provider.clone(),
            model: Some(self.model.clone()),
            effort: self.effort.clone(),
            selection_reason: self.selection_reason.clone(),
            state: self.state,
            started_at: Some(self.started_at),
            duration_ms: self
                .ended_at
                .map(|ended| elapsed_ms(self.started_at, ended)),
            exit_code: self.exit_code,
            assigned_files: task.map(|task| task.files.clone()).unwrap_or_default(),
            report: self.report.clone(),
        }
    }

    pub fn observed_run(&self, run_id: Uuid) -> ObservedRun {
        ObservedRun {
            run_id: Some(run_id),
            launch_id: Some(self.launch_id),
            integration: self.integration.clone(),
            session_id: self.session_id.clone(),
            cwd: self.cwd.clone(),
            started_at: self.started_at,
            stdout: self.stdout_path.clone(),
            stderr: self.stderr_path.clone(),
            report: None,
            outcome: None,
        }
    }

    pub fn context(&self, run_id: Uuid) -> TranscriptContext {
        TranscriptContext {
            run_id,
            agent_id: launch_agent(self.launch_id),
            parent_agent_id: Some(ROOT_AGENT_ID.into()),
            role: Some(self.role),
            provider: self.provider.clone(),
            model: Some(self.model.clone()),
            effort: self.effort.clone(),
            received_at: Utc::now(),
            correlation: HashMap::new(),
        }
    }
}

pub(super) fn elapsed_ms(started: DateTime<Utc>, ended: DateTime<Utc>) -> u64 {
    u64::try_from((ended - started).num_milliseconds()).unwrap_or(0)
}

#[derive(Default)]
pub(super) struct Watched {
    stamp: Option<(u64, SystemTime)>,
}

impl Watched {
    pub fn changed<T: DeserializeOwned>(&mut self, path: &Path) -> Option<T> {
        let stamp = fs::symlink_metadata(path)
            .ok()
            .and_then(|metadata| Some((metadata.len(), metadata.modified().ok()?)));
        if stamp.is_none() || stamp == self.stamp {
            return None;
        }
        self.stamp = stamp;
        read_json(path)
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    if !is_plain_file(path) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(FILE_LIMIT + 1).read_to_end(&mut bytes))
        .ok()?;
    (bytes.len() as u64 <= FILE_LIMIT)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten()
}

pub(super) fn record_files(workers: &Path) -> Vec<(Uuid, PathBuf)> {
    let Ok(entries) = fs::read_dir(workers) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "json" {
                return None;
            }
            let stem = path.file_stem()?.to_str()?;
            let launch_id = Uuid::parse_str(stem).ok()?;
            (launch_id.to_string() == stem).then_some((launch_id, path))
        })
        .collect()
}
