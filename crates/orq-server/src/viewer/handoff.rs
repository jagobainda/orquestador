use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use orq_core::projection::{Worker, WorkerRole, launch_agent_id};
use orq_engine::providers::{ObservedRun, TranscriptContext};
use orq_engine::supervisor::worker::LaunchRecord;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::tail::is_plain_file;

const FILE_LIMIT: u64 = 1 << 20;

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

pub(super) struct Assignment {
    pub role: Option<WorkerRole>,
    pub phase: Option<String>,
    pub files: Vec<String>,
}

impl Plan {
    fn task(&self, id: Option<&str>) -> Option<&PlanTask> {
        let id = id?;
        self.tasks.iter().find(|task| task.id == id)
    }
}

pub(super) fn assignment(
    task_id: Option<&str>,
    fallback: Option<WorkerRole>,
    plan: &Plan,
) -> Assignment {
    let task = plan.task(task_id);
    let phase = task.and_then(|task| task.phase.clone());
    Assignment {
        role: phase.as_deref().and_then(phase_role).or(fallback),
        phase,
        files: task.map(|task| task.files.clone()).unwrap_or_default(),
    }
}

fn phase_role(phase: &str) -> Option<WorkerRole> {
    match phase {
        "pistas" => Some(WorkerRole::Implementation),
        "exploracion" | "integracion" | "revision" => WorkerRole::from_legacy(phase),
        _ => None,
    }
}

pub(super) fn worker(record: &LaunchRecord, parent: &str, plan: &Plan) -> Worker {
    let task = plan.task(record.task_id.as_deref());
    Worker {
        id: launch_agent_id(record.launch_id),
        parent_id: Some(parent.into()),
        phase: task.and_then(|task| task.phase.clone()),
        role: Some(record.role),
        provider: record.provider.clone(),
        model: Some(record.model.clone()),
        effort: record.effort.clone(),
        selection_reason: record.selection_reason.clone(),
        state: record.state,
        started_at: Some(record.started_at),
        duration_ms: record
            .ended_at
            .map(|ended| elapsed_ms(record.started_at, ended)),
        exit_code: record.exit_code,
        assigned_files: task.map(|task| task.files.clone()).unwrap_or_default(),
        report: record.report.clone(),
    }
}

pub(super) fn observed_run(record: &LaunchRecord, run_id: Uuid) -> ObservedRun {
    ObservedRun {
        run_id: Some(run_id),
        launch_id: Some(record.launch_id),
        integration: record.integration.clone(),
        session_id: record.session_id.clone(),
        cwd: record.cwd.clone().into(),
        started_at: record.started_at,
        stdout: record.stdout_path.clone().into(),
        stderr: record.stderr_path.clone().into(),
        report: None,
        outcome: None,
    }
}

pub(super) fn context(record: &LaunchRecord, parent: &str, run_id: Uuid) -> TranscriptContext {
    TranscriptContext {
        run_id,
        agent_id: launch_agent_id(record.launch_id),
        parent_agent_id: Some(parent.into()),
        role: Some(record.role),
        provider: record.provider.clone(),
        model: Some(record.model.clone()),
        effort: record.effort.clone(),
        received_at: Utc::now(),
        correlation: HashMap::new(),
        consoles: HashMap::new(),
        held: Vec::new(),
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
