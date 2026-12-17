use std::path::Path;

use rusqlite::types::Value as SqlValue;
use serde_json::{Map, Value, json};

use super::outcome::INFRASTRUCTURE_CAUSE;
use super::{LaunchError, access};
use crate::providers::WorkerExit;
use crate::store::history::{History, HistoryError, normalized_tokens};
use crate::store::paths::DataRoot;
use crate::store::portable;

const CLOSE_KEYS: [&str; 5] = [
    "estado",
    "causa_fallo",
    "codigo_salida",
    "duracion_s",
    "fin",
];
const MERGED_METRICS: [&str; 2] = ["aviso", "reset_cuota"];

#[derive(Clone, Copy)]
pub struct Assignment<'a> {
    pub id: i64,
    pub history: &'a Path,
    pub causes: &'a [&'a str],
}

impl Assignment<'_> {
    fn with_history<T>(
        &self,
        root: &DataRoot,
        work: impl FnOnce(&mut History) -> Result<T, HistoryError>,
    ) -> Result<T, LaunchError> {
        let _lock = root
            .holds(self.history)
            .then(|| portable::lock_shared(root).map_err(access(&root.data_lock())))
            .transpose()?;
        Ok(work(&mut History::open(self.history)?)?)
    }
}

pub fn close_unstarted(assignment: &Assignment<'_>, root: &DataRoot) -> Result<(), LaunchError> {
    let id = Value::from(assignment.id);
    let closure = Map::from_iter([
        ("estado".into(), json!(WorkerExit::Fallido)),
        ("causa_fallo".into(), INFRASTRUCTURE_CAUSE.into()),
        ("duracion_s".into(), 0.0.into()),
        ("codigo_salida".into(), Value::Null),
    ]);
    assignment.with_history(root, |history| {
        history
            .close_if_launched(&id, &closure, assignment.causes)
            .map(drop)
    })
}

pub(super) struct Tracked<'a> {
    root: &'a DataRoot,
    current: Option<(Assignment<'a>, Vec<SqlValue>)>,
    pub warning: Option<String>,
}

impl<'a> Tracked<'a> {
    pub fn open(
        assignment: Option<Assignment<'a>>,
        root: &'a DataRoot,
    ) -> Result<Self, LaunchError> {
        let current = assignment
            .map(|assignment| {
                let identity = assignment
                    .with_history(root, |history| history.assignment_identity(assignment.id))?
                    .ok_or_else(|| {
                        LaunchError::Rejected(format!("asignación {} inexistente", assignment.id))
                    })?;
                Ok::<_, LaunchError>((assignment, identity))
            })
            .transpose()?;
        Ok(Self {
            root,
            current,
            warning: None,
        })
    }

    pub fn record_pid(&mut self, pid: u32) -> Result<(), LaunchError> {
        self.record(|history, assignment| history.update_assignment_pid(assignment.id, pid.into()))
            .map(drop)
    }

    pub fn close(&mut self, meta: &mut Map<String, Value>) -> Result<(), LaunchError> {
        let Some(id) = self.current.as_ref().map(|(assignment, _)| assignment.id) else {
            return Ok(());
        };
        let outcome = CLOSE_KEYS.into_iter().map(|key| {
            let value = meta.get(key).cloned().unwrap_or(Value::Null);
            (key.to_owned(), value)
        });
        let merged = MERGED_METRICS
            .into_iter()
            .filter_map(|key| meta.get(key).map(|value| (key.to_owned(), value.clone())));
        let tokens = meta
            .get("metadatos")
            .and_then(|metadata| metadata.get("tokens"))
            .and_then(|tokens| normalized_tokens(tokens).ok())
            .map(|tokens| ("tokens".to_owned(), tokens));
        let closure = outcome.chain(merged).chain(tokens).collect();
        if self.record(|history, assignment| {
            history.close_assignment(&id.into(), &closure, assignment.causes)
        })? {
            meta.insert("asignacion_id".into(), id.into());
        }
        Ok(())
    }

    fn record(
        &mut self,
        write: impl FnOnce(&mut History, &Assignment<'_>) -> Result<(), HistoryError>,
    ) -> Result<bool, LaunchError> {
        let Some((assignment, identity)) = &self.current else {
            return Ok(false);
        };
        let current = assignment.with_history(self.root, |history| {
            if history.assignment_identity(assignment.id)?.as_ref() != Some(identity) {
                return Ok(false);
            }
            write(history, assignment).map(|()| true)
        })?;
        if !current {
            self.warning = Some(format!(
                "aviso: el histórico {} cambió durante el trabajo; no se registra la asignación {}",
                assignment.history.display(),
                assignment.id
            ));
            self.current = None;
        }
        Ok(current)
    }
}
