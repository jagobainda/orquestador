use std::env;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SubsecRound, Utc};
use orq_core::plan::{Plan, PlanError, PlanValidation, validate_plan};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::CommandError;
use super::context::CommandContext;
use crate::store::config::write_atomic;
use crate::store::paths::DataRoot;
use crate::supervisor::worker::{HostedRun, RUN_ID_ENV};

const SNAPSHOT_LIMIT: usize = 1024 * 1024;
const WARNING_CHARS: usize = 300;

pub struct PlanOutcome {
    pub validation: PlanValidation,
    pub handoff_warning: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot<'a> {
    validated_at: DateTime<Utc>,
    tasks: Vec<SnapshotTask<'a>>,
}

#[derive(Serialize)]
struct SnapshotTask<'a> {
    id: &'a str,
    phase: Option<&'a str>,
    files: &'a [String],
}

pub fn validate(context: &CommandContext, plan: &Value) -> Result<PlanOutcome, CommandError> {
    let plan = Plan::from_text(&plan.to_string()).map_err(|error| match error {
        PlanError::MissingTaskId => CommandError::Rejected(error.to_string()),
        PlanError::InvalidDocument { .. } => CommandError::Invalid(error.to_string()),
    })?;
    let validation = validate_plan(&plan);
    let handoff_warning = hosted_run_dir(&context.root)
        .filter(|_| validation.errors.is_empty())
        .and_then(|dir| {
            let path = dir.join("plan.json");
            write_snapshot(&path, &plan).err().map(|error| {
                warning(&format!(
                    "aviso: no se pudo escribir la instantánea del plan {}: {error}",
                    path.display()
                ))
            })
        });
    Ok(PlanOutcome {
        validation,
        handoff_warning,
    })
}

fn hosted_run_dir(root: &DataRoot) -> Option<PathBuf> {
    HostedRun::from_env(root)?;
    let run_id = Uuid::parse_str(&env::var(RUN_ID_ENV).ok()?).ok()?;
    Some(root.run_dir(run_id))
}

fn write_snapshot(path: &Path, plan: &Plan) -> Result<(), CommandError> {
    let snapshot = Snapshot {
        validated_at: Utc::now().trunc_subsecs(0),
        tasks: plan
            .tasks
            .iter()
            .map(|task| SnapshotTask {
                id: &task.id,
                phase: task.phase.as_deref(),
                files: &task.files,
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(&snapshot)?;
    if bytes.len() <= SNAPSHOT_LIMIT {
        write_atomic(path, &bytes)?;
    }
    Ok(())
}

fn warning(line: &str) -> String {
    line.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(WARNING_CHARS)
        .collect()
}
