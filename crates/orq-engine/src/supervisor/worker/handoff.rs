use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use orq_core::projection::{WorkerRole, WorkerState};
use orq_core::secrets::bounded_text;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::store::config::write_atomic;
use crate::store::paths::DataRoot;

pub const RUN_ID_ENV: &str = "ORQ_APP_RUN_ID";
pub const RUN_DIR_ENV: &str = "ORQ_APP_RUN_DIR";

const REPORT_LIMIT: usize = 64 * 1024;
const WARNING_CHARS: usize = 300;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedRun {
    run_id: Uuid,
    workers: PathBuf,
}

impl HostedRun {
    pub fn from_env(root: &DataRoot) -> Option<Self> {
        Self::resolve(root, env::var_os(RUN_ID_ENV)?, env::var_os(RUN_DIR_ENV)?)
    }

    pub fn resolve(root: &DataRoot, run_id: OsString, run_dir: OsString) -> Option<Self> {
        let run_id = Uuid::parse_str(run_id.to_str()?).ok()?;
        let expected = root.run_dir(run_id);
        let given = PathBuf::from(run_dir);
        let same = is_plain_dir(&given)
            && is_plain_dir(&expected)
            && given.canonicalize().ok()? == expected.canonicalize().ok()?;
        same.then(|| Self {
            run_id,
            workers: expected.join("workers"),
        })
    }

    pub(super) fn start(&self, record: LaunchRecord) -> Handoff {
        let mut handoff = Handoff {
            run_id: self.run_id,
            path: self.workers.join(format!("{}.json", record.launch_id)),
            record,
            warning: None,
        };
        handoff.save();
        handoff
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRecord {
    pub launch_id: Uuid,
    pub assignment_id: Option<i64>,
    pub task_id: Option<String>,
    pub provider: String,
    pub integration: String,
    pub model: String,
    pub effort: Option<String>,
    pub role: WorkerRole,
    pub selection_reason: Option<String>,
    pub cwd: String,
    pub pid: Option<u32>,
    pub meta_path: String,
    pub stdout_path: String,
    pub stderr_path: String,
    pub report_path: Option<String>,
    pub session_id: Option<String>,
    pub state: WorkerState,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub exit_code: Option<i64>,
    pub report: Option<String>,
}

pub(super) struct Terminal {
    pub state: WorkerState,
    pub ended_at: DateTime<Utc>,
    pub exit_code: Option<i64>,
    pub session_id: Option<String>,
    pub report: Option<String>,
}

pub(super) struct Handoff {
    run_id: Uuid,
    path: PathBuf,
    record: LaunchRecord,
    warning: Option<String>,
}

impl Handoff {
    pub fn run_id(&self) -> Uuid {
        self.run_id
    }

    pub fn launch_id(&self) -> Uuid {
        self.record.launch_id
    }

    pub fn running(&mut self, pid: u32) {
        self.record.pid = Some(pid);
        self.record.state = WorkerState::Running;
        self.save();
    }

    pub fn finish(&mut self, terminal: Terminal) {
        self.record.state = terminal.state;
        self.record.ended_at = Some(terminal.ended_at);
        self.record.exit_code = terminal.exit_code;
        self.record.session_id = terminal.session_id;
        self.record.report = terminal
            .report
            .map(|text| bounded_text(&text, REPORT_LIMIT));
        self.save();
    }

    pub fn is_finished(&self) -> bool {
        self.record.ended_at.is_some()
    }

    pub fn into_warning(self) -> Option<String> {
        self.warning
    }

    fn save(&mut self) {
        let written = serde_json::to_vec(&self.record)
            .map_err(io::Error::other)
            .and_then(|bytes| write_atomic(&self.path, &bytes));
        if let Err(error) = written
            && self.warning.is_none()
        {
            let line = format!(
                "aviso: no se pudo escribir el registro de lanzamiento {}: {error}",
                self.path.display()
            );
            self.warning = Some(
                line.chars()
                    .map(|character| {
                        if character.is_control() {
                            ' '
                        } else {
                            character
                        }
                    })
                    .take(WARNING_CHARS)
                    .collect(),
            );
        }
    }
}

pub(super) fn report_text(path: Option<&Path>, fallback: Option<&str>) -> Option<String> {
    let mut bytes = Vec::new();
    match path.map(File::open) {
        Some(Ok(file)) => file
            .take(2 * REPORT_LIMIT as u64)
            .read_to_end(&mut bytes)
            .ok()
            .map(|_| String::from_utf8_lossy(&bytes).into_owned()),
        _ => fallback.map(str::to_owned),
    }
}

fn is_plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_dir() && !is_reparse_point(&metadata))
}

#[cfg(windows)]
pub fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
pub fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}
