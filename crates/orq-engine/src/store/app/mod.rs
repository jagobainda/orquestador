use std::fs;
use std::io;

use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use orq_core::event::{INPUT_SUMMARY_LIMIT, TEXT_LIMIT};
use orq_core::projection::{
    ClosedInteraction, FramePayload, InteractionOutcome, OpenedInteraction, Project, Run,
    RunEventFrame, RunState, Worker,
};
use orq_core::secrets::bounded_text;
use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Params, Row, TransactionBehavior, params};
use rusqlite_migration::{M, Migrations};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::store::legacy::{configure, enable_wal, user_version};
use crate::store::paths::DataRoot;

pub const SCHEMA_VERSION: i64 = 1;

pub const SCHEMA_V1: &str = "
CREATE TABLE projects (
  id TEXT PRIMARY KEY,
  path TEXT UNIQUE NOT NULL,
  last_opened_at TEXT NOT NULL
);
CREATE TABLE runs (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  state TEXT NOT NULL,
  started_at TEXT NOT NULL,
  ended_at TEXT,
  host_session_id TEXT,
  resume_command TEXT,
  last_seq INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE run_events (
  run_id TEXT NOT NULL REFERENCES runs(id),
  seq INTEGER NOT NULL,
  type TEXT NOT NULL,
  payload TEXT NOT NULL,
  PRIMARY KEY (run_id, seq)
);
";

static STEPS: [M<'static>; 1] = [M::up(SCHEMA_V1)];
static MIGRATIONS: Migrations<'static> = Migrations::from_slice(&STEPS);

const PROJECT_COLUMNS: &str = "id, path, last_opened_at";
const RUN_COLUMNS: &str =
    "id, project_id, state, started_at, ended_at, host_session_id, resume_command";

#[derive(Debug, thiserror::Error)]
pub enum AppStoreError {
    #[error("{0}")]
    Rejected(String),
    #[error("no existe {0}")]
    NotFound(&'static str),
    #[error("transición de estado no válida: {from:?} → {to:?}")]
    InvalidTransition { from: RunState, to: RunState },
    #[error("error de la base de datos de la aplicación: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("error al migrar la base de datos de la aplicación: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("JSON no válido en la base de datos de la aplicación: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no se pudo preparar la base de datos de la aplicación: {0}")]
    Io(#[from] io::Error),
}

const MISSING_RUN: AppStoreError = AppStoreError::NotFound("la ejecución");

#[derive(Debug, Clone, PartialEq)]
pub struct EventPage {
    pub events: Vec<RunEventFrame>,
    pub next: u64,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunSnapshot {
    pub run: Run,
    pub workers: Vec<Worker>,
    pub cursor: u64,
}

pub struct AppStore {
    conn: Connection,
}

impl AppStore {
    pub fn open(root: &DataRoot) -> Result<Self, AppStoreError> {
        fs::create_dir_all(root.path())?;
        let mut conn = Connection::open(root.app_db())?;
        configure(&conn)?;
        let version = user_version(&conn)?;
        if version > SCHEMA_VERSION {
            return Err(AppStoreError::Rejected(format!(
                "base de datos de la aplicación con esquema {version}, más nuevo que este código ({SCHEMA_VERSION})"
            )));
        }
        enable_wal(&conn)?;
        conn.set_transaction_behavior(TransactionBehavior::Immediate);
        MIGRATIONS.to_latest(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn open_project(&mut self, path: &str) -> Result<Project, AppStoreError> {
        let sql = format!(
            "INSERT INTO projects (id, path, last_opened_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET last_opened_at = excluded.last_opened_at
             RETURNING {PROJECT_COLUMNS}"
        );
        let params = params![Uuid::new_v4().to_string(), path, timestamp(now())];
        Ok(self.conn.query_row(&sql, params, project_row)?)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, AppStoreError> {
        self.projects("ORDER BY last_opened_at DESC", [])
    }

    pub fn project(&self, id: Uuid) -> Result<Option<Project>, AppStoreError> {
        Ok(self.projects("WHERE id = ?1", [id.to_string()])?.pop())
    }

    pub fn create_run(&mut self, project_id: Uuid) -> Result<RunEventFrame, AppStoreError> {
        self.write(|conn| {
            let run = Run {
                id: Uuid::new_v4(),
                project_id,
                state: RunState::Starting,
                started_at: now(),
                ended_at: None,
                host_session_id: None,
                resume_command: None,
            };
            let inserted = conn.execute(
                "INSERT INTO runs (id, project_id, state, started_at)
                 SELECT ?1, id, ?3, ?4 FROM projects WHERE id = ?2",
                params![
                    run.id.to_string(),
                    project_id.to_string(),
                    state_text(run.state)?,
                    timestamp(run.started_at)
                ],
            )?;
            if inserted == 0 {
                return Err(AppStoreError::NotFound("el proyecto"));
            }
            insert_frame(conn, run.id, FramePayload::RunUpdated(run))
        })
    }

    pub fn transition(
        &mut self,
        run_id: Uuid,
        state: RunState,
    ) -> Result<Option<RunEventFrame>, AppStoreError> {
        self.write(|conn| update_run(conn, run_id, |run| transition(run, state)))
    }

    pub fn set_session(
        &mut self,
        run_id: Uuid,
        host_session_id: Option<&str>,
        resume_command: Option<&str>,
    ) -> Result<Option<RunEventFrame>, AppStoreError> {
        self.write(|conn| {
            update_run(conn, run_id, |run| {
                run.host_session_id = host_session_id.map(|id| bounded_text(id, TEXT_LIMIT));
                run.resume_command =
                    resume_command.map(|command| bounded_text(command, TEXT_LIMIT));
                Ok(())
            })
        })
    }

    pub fn list_runs(&self, project_id: Uuid) -> Result<Vec<Run>, AppStoreError> {
        query_runs(
            &self.conn,
            "WHERE project_id = ?1",
            [project_id.to_string()],
        )
    }

    pub fn append(
        &mut self,
        run_id: Uuid,
        payload: FramePayload,
    ) -> Result<RunEventFrame, AppStoreError> {
        if matches!(payload, FramePayload::RunUpdated(_)) {
            return Err(AppStoreError::Rejected(
                "los cambios de la ejecución se registran con sus operaciones propias".into(),
            ));
        }
        self.write(|conn| insert_frame(conn, run_id, payload))
    }

    pub fn events_after(
        &self,
        run_id: Uuid,
        after: u64,
        limit: u32,
    ) -> Result<EventPage, AppStoreError> {
        let mut events = self.frames(run_id, after, i64::from(limit) + 1)?;
        let has_more = events.len() > limit as usize;
        events.truncate(limit as usize);
        let next = events.last().map_or(after, |frame| frame.seq);
        Ok(EventPage {
            events,
            next,
            has_more,
        })
    }

    pub fn replay(&self, run_id: Uuid) -> Result<Vec<RunEventFrame>, AppStoreError> {
        self.frames(run_id, 0, -1)
    }

    pub fn snapshot(&self, run_id: Uuid) -> Result<Option<RunSnapshot>, AppStoreError> {
        let sql = format!("SELECT {RUN_COLUMNS}, last_seq FROM runs WHERE id = ?1");
        let Some((run, cursor)) = self
            .conn
            .query_row(&sql, [run_id.to_string()], |row| {
                Ok((run_row(row)?, row.get::<_, i64>(7)?))
            })
            .optional()?
        else {
            return Ok(None);
        };
        let mut statement = self.conn.prepare(
            "SELECT payload FROM run_events
             WHERE run_id = ?1 AND type = 'worker.upserted' AND seq <= ?2 ORDER BY seq",
        )?;
        let mut workers: Vec<Worker> = Vec::new();
        for payload in statement.query_map(params![run_id.to_string(), cursor], |row| {
            row.get::<_, String>(0)
        })? {
            let worker: Worker = serde_json::from_str(&payload?)?;
            match workers.iter_mut().find(|known| known.id == worker.id) {
                Some(known) => *known = worker,
                None => workers.push(worker),
            }
        }
        Ok(Some(RunSnapshot {
            run,
            workers,
            cursor: cursor.unsigned_abs(),
        }))
    }

    pub fn recover_interrupted_runs(&mut self) -> Result<Vec<RunEventFrame>, AppStoreError> {
        self.write(|conn| {
            let mut frames = Vec::new();
            for run in active_runs(conn)? {
                for id in pending_interactions(conn, run.id)? {
                    let outcome = InteractionOutcome::Expired;
                    let closed = FramePayload::InteractionClosed(ClosedInteraction { id, outcome });
                    frames.push(insert_frame(conn, run.id, closed)?);
                }
                frames.extend(update_run(conn, run.id, |run| {
                    transition(run, RunState::Interrupted)
                })?);
            }
            Ok(frames)
        })
    }

    fn write<T>(
        &mut self,
        operation: impl FnOnce(&Connection) -> Result<T, AppStoreError>,
    ) -> Result<T, AppStoreError> {
        let tx = self.conn.transaction()?;
        let result = operation(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    fn projects(&self, clause: &str, params: impl Params) -> Result<Vec<Project>, AppStoreError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects {clause}");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params, project_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn frames(
        &self,
        run_id: Uuid,
        after: u64,
        limit: i64,
    ) -> Result<Vec<RunEventFrame>, AppStoreError> {
        let mut statement = self.conn.prepare(
            "SELECT seq, type, payload FROM run_events
             WHERE run_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let after = i64::try_from(after).unwrap_or(i64::MAX);
        let rows = statement.query_map(params![run_id.to_string(), after, limit], frame_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn query_runs(
    conn: &Connection,
    clause: &str,
    params: impl Params,
) -> Result<Vec<Run>, AppStoreError> {
    let sql = format!("SELECT {RUN_COLUMNS} FROM runs {clause} ORDER BY rowid DESC");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(params, run_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn active_runs(conn: &Connection) -> Result<Vec<Run>, AppStoreError> {
    let mut runs = query_runs(conn, "", [])?;
    runs.retain(|run| !is_terminal(run.state));
    Ok(runs)
}

fn pending_interactions(conn: &Connection, run_id: Uuid) -> Result<Vec<Uuid>, AppStoreError> {
    let mut statement = conn.prepare(
        "SELECT json_extract(payload, '$.id') FROM run_events
         WHERE run_id = ?1 AND type = 'interaction.opened'
         EXCEPT
         SELECT json_extract(payload, '$.id') FROM run_events
         WHERE run_id = ?1 AND type = 'interaction.closed'",
    )?;
    let rows = statement.query_map([run_id.to_string()], |row| decoded(row, 0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn update_run(
    conn: &Connection,
    run_id: Uuid,
    change: impl FnOnce(&mut Run) -> Result<(), AppStoreError>,
) -> Result<Option<RunEventFrame>, AppStoreError> {
    let mut run = query_runs(conn, "WHERE id = ?1", [run_id.to_string()])?
        .pop()
        .ok_or(MISSING_RUN)?;
    let before = run.clone();
    change(&mut run)?;
    if run == before {
        return Ok(None);
    }
    conn.execute(
        "UPDATE runs SET state = ?2, ended_at = ?3, host_session_id = ?4, resume_command = ?5
         WHERE id = ?1",
        params![
            run_id.to_string(),
            state_text(run.state)?,
            run.ended_at.map(timestamp),
            run.host_session_id,
            run.resume_command
        ],
    )?;
    insert_frame(conn, run_id, FramePayload::RunUpdated(run)).map(Some)
}

fn transition(run: &mut Run, to: RunState) -> Result<(), AppStoreError> {
    let from = run.state;
    if from == to {
        return Ok(());
    }
    if !is_allowed(from, to) {
        return Err(AppStoreError::InvalidTransition { from, to });
    }
    run.state = to;
    if is_terminal(to) {
        run.ended_at = Some(now());
    }
    Ok(())
}

fn is_allowed(from: RunState, to: RunState) -> bool {
    if is_terminal(from) || to == RunState::Starting {
        return false;
    }
    if is_terminal(to) {
        return true;
    }
    match (from, to) {
        (RunState::Stopping, _) => false,
        (_, RunState::Paused) => matches!(
            from,
            RunState::Running | RunState::Idle | RunState::AwaitingInput
        ),
        (RunState::Paused, _) => matches!(
            to,
            RunState::Running | RunState::AwaitingInput | RunState::Stopping
        ),
        _ => true,
    }
}

fn is_terminal(state: RunState) -> bool {
    matches!(
        state,
        RunState::Completed | RunState::Failed | RunState::Canceled | RunState::Interrupted
    )
}

fn insert_frame(
    conn: &Connection,
    run_id: Uuid,
    payload: FramePayload,
) -> Result<RunEventFrame, AppStoreError> {
    let payload = match payload {
        FramePayload::InteractionOpened(OpenedInteraction::Full(interaction)) => {
            FramePayload::InteractionOpened(OpenedInteraction::Ref(interaction.reference()))
        }
        payload => payload,
    };
    let mut value = serde_json::to_value(payload)?;
    sanitize(&mut value, TEXT_LIMIT);
    let seq: i64 = conn
        .query_row(
            "UPDATE runs SET last_seq = last_seq + 1 WHERE id = ?1 RETURNING last_seq",
            [run_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(MISSING_RUN)?;
    conn.execute(
        "INSERT INTO run_events (run_id, seq, type, payload) VALUES (?1, ?2, ?3, ?4)",
        params![
            run_id.to_string(),
            seq,
            value["type"].as_str(),
            value["data"].to_string()
        ],
    )?;
    Ok(frame(seq.unsigned_abs(), value)?)
}

fn sanitize(value: &mut Value, limit: usize) {
    match value {
        Value::String(text) => *text = bounded_text(text, limit),
        Value::Array(items) => items.iter_mut().for_each(|item| sanitize(item, limit)),
        Value::Object(fields) => {
            for (key, field) in fields {
                if key == "console"
                    && let Some(command) = field.get_mut("command")
                {
                    sanitize(command, INPUT_SUMMARY_LIMIT);
                }
                let limit = if key == "inputSummary" {
                    INPUT_SUMMARY_LIMIT
                } else {
                    limit
                };
                sanitize(field, limit);
            }
        }
        _ => {}
    }
}

fn frame(seq: u64, value: Value) -> Result<RunEventFrame, serde_json::Error> {
    Ok(RunEventFrame {
        seq,
        payload: serde_json::from_value(value)?,
    })
}

fn frame_row(row: &Row<'_>) -> rusqlite::Result<RunEventFrame> {
    let kind: String = row.get(1)?;
    let data: Value =
        serde_json::from_str(&row.get::<_, String>(2)?).map_err(|error| invalid(2, error))?;
    frame(
        row.get::<_, i64>(0)?.unsigned_abs(),
        json!({"type": kind, "data": data}),
    )
    .map_err(|error| invalid(2, error))
}

fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: decoded(row, 0)?,
        path: row.get(1)?,
        last_opened_at: decoded(row, 2)?,
    })
}

fn run_row(row: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: decoded(row, 0)?,
        project_id: decoded(row, 1)?,
        state: decoded(row, 2)?,
        started_at: decoded(row, 3)?,
        ended_at: decoded(row, 4)?,
        host_session_id: row.get(5)?,
        resume_command: row.get(6)?,
    })
}

fn decoded<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: Option<String> = row.get(index)?;
    serde_json::from_value(text.map_or(Value::Null, Value::String))
        .map_err(|error| invalid(index, error))
}

fn invalid(index: usize, error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
}

fn state_text(state: RunState) -> Result<String, serde_json::Error> {
    Ok(serde_json::to_string(&state)?.trim_matches('"').to_owned())
}

fn now() -> DateTime<Utc> {
    Utc::now().trunc_subsecs(6)
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Micros, true)
}
