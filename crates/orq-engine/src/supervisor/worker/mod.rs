mod legacy;
mod progress;
mod resources;
mod tail;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use orq_core::config::Integration;
use orq_core::python::python_text_mode;
use orq_core::rounding::round_half_even;
use rusqlite::types::Value as SqlValue;
use serde_json::{Map, Value, json};

pub use progress::ProgressSink;

use self::legacy::{iso, now, path_text, read_briefs, suffixed, write_meta};
use self::progress::Progress;
use super::process::{CommandSpec, StopReason, resolve_executable, spawn_files, validate_argv};
use crate::providers::{
    AdapterError, LaunchRequest, LaunchSpec, ObservedRun, ProviderAdapter, ProviderIo,
    SessionMetadata, WorkerExit, WorkerOutcome,
};
use crate::store::legacy::{History, HistoryError};
use crate::store::paths::DataRoot;
use crate::store::portable;

const REPORT_ORIGIN: &str = "último mensaje del trabajador";
const TIMEOUT_CAUSE: &str = "infraestructura";

pub struct WorkerLaunch<'a> {
    pub adapter: &'a dyn ProviderAdapter,
    pub integration: &'a Integration,
    pub io: &'a ProviderIo,
    pub provider: &'a str,
    pub request: LaunchRequest,
    pub meta: PathBuf,
    pub timeout_s: i64,
    pub assignment: Option<Assignment<'a>>,
    pub data_root: &'a DataRoot,
    pub progress: Option<ProgressSink<'a>>,
}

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
        let _lock = (self.history == root.history())
            .then(|| portable::lock_shared(root))
            .transpose()?;
        Ok(work(&mut History::open(self.history)?)?)
    }
}

#[derive(Debug)]
pub struct LaunchOutcome {
    pub meta: Map<String, Value>,
    pub history_warning: Option<String>,
}

impl LaunchOutcome {
    pub fn completed(&self) -> bool {
        self.meta["estado"] == "terminado"
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error(transparent)]
    Adapter(#[from] AdapterError),
    #[error("{0}")]
    Rejected(String),
    #[error("integración nativa: lánzala con la herramienta del orquestador usando 'comando'")]
    Native,
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn cancel(meta: &Path) -> io::Result<Value> {
    fs::write(meta.with_extension("cancelar"), "cancelar")?;
    Ok(json!({"solicitado": true, "meta": meta.display().to_string()}))
}

pub fn launch(launch: WorkerLaunch<'_>) -> Result<LaunchOutcome, LaunchError> {
    let WorkerLaunch {
        adapter,
        integration,
        io,
        provider,
        mut request,
        meta: meta_path,
        timeout_s,
        assignment,
        data_root,
        progress,
    } = launch;
    let mut identity = None;
    if let Some(assignment) = &assignment {
        let found = assignment.with_history(data_root, |history| {
            history.assignment_identity(assignment.id)
        })?;
        identity = Some(found.ok_or_else(|| {
            LaunchError::Rejected(format!("asignación {} inexistente", assignment.id))
        })?);
    }
    let by_file = adapter
        .descriptor()
        .integrations
        .iter()
        .any(|descriptor| descriptor.id == integration.adaptador && descriptor.brief_by_file);
    let mut brief = None;
    if by_file {
        let text = read_briefs(&request.briefs)?;
        let combined = meta_path.with_extension("brief.md");
        fs::write(&combined, &text)?;
        request.brief_ref = Some(std::path::absolute(&combined)?);
        brief = Some(text);
    }
    let spec = adapter.command(integration, &request, io)?;
    let LaunchSpec::Process(process) = &spec else {
        return Err(LaunchError::Native);
    };
    let executable = resolve_executable(&process.executable).map_err(rejected)?;
    let brief = match brief {
        Some(text) => text,
        None => read_briefs(&request.briefs)?,
    };
    let input = adapter.input(&spec, &brief)?;
    validate_argv(&executable, &process.args).map_err(rejected)?;
    resources::materialize(data_root, &process.resources)?;

    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout_s.try_into().unwrap_or(0));
    let started_at = now();
    let base = meta_path.with_extension("");
    let stdout = suffixed(&base, ".stdout.log");
    let stderr = suffixed(&base, ".stderr.log");
    let mut argv = vec![executable.display().to_string()];
    argv.extend(process.args.iter().cloned());
    let meta: Map<String, Value> = Map::from_iter([
        ("argv".into(), json!(argv)),
        ("cwd".into(), path_text(&request.project).into()),
        ("inicio".into(), iso(started_at).into()),
        ("estado".into(), "en_curso".into()),
        ("timeout_s".into(), timeout_s.into()),
        ("stdout".into(), path_text(&stdout).into()),
        ("stderr".into(), path_text(&stderr).into()),
    ]);
    let mut command = CommandSpec::new(executable);
    command.args = process.args.clone();
    command.cwd = Some(request.project.clone());
    command.env_set = process
        .env
        .iter()
        .map(|(key, value)| (key.into(), value.into()))
        .collect();

    let mut worker = Worker {
        adapter,
        io,
        integration: &integration.adaptador,
        request: &request,
        meta_path: &meta_path,
        data_root,
        assignment: assignment.as_ref().zip(identity),
        provider,
        progress,
        history_warning: None,
        started_at,
        stdout,
        stderr,
        meta,
    };
    worker.supervise(&command, input, started, deadline)?;
    Ok(LaunchOutcome {
        meta: worker.meta,
        history_warning: worker.history_warning,
    })
}

struct Worker<'a> {
    adapter: &'a dyn ProviderAdapter,
    io: &'a ProviderIo,
    integration: &'a str,
    request: &'a LaunchRequest,
    meta_path: &'a Path,
    data_root: &'a DataRoot,
    assignment: Option<(&'a Assignment<'a>, Vec<SqlValue>)>,
    provider: &'a str,
    progress: Option<ProgressSink<'a>>,
    history_warning: Option<String>,
    started_at: DateTime<Utc>,
    stdout: PathBuf,
    stderr: PathBuf,
    meta: Map<String, Value>,
}

impl Worker<'_> {
    fn record(
        &mut self,
        write: impl FnOnce(&mut History, &Assignment<'_>) -> Result<(), HistoryError>,
    ) -> Result<bool, LaunchError> {
        let Some((assignment, identity)) = &self.assignment else {
            return Ok(false);
        };
        let current = assignment.with_history(self.data_root, |history| {
            if history.assignment_identity(assignment.id)?.as_ref() != Some(identity) {
                return Ok(false);
            }
            write(history, assignment).map(|()| true)
        })?;
        if !current {
            self.history_warning = Some(format!(
                "aviso: el histórico {} cambió durante el trabajo; no se registra la asignación {}",
                assignment.history.display(),
                assignment.id
            ));
            self.assignment = None;
        }
        Ok(current)
    }

    fn supervise(
        &mut self,
        command: &CommandSpec,
        input: Vec<u8>,
        started: Instant,
        deadline: Instant,
    ) -> Result<(), LaunchError> {
        let marker = self.meta_path.with_extension("cancelar");
        remove_marker(&marker)?;
        let mut process = spawn_files(
            command,
            File::create(&self.stdout)?,
            File::create(&self.stderr)?,
        )?;
        let pid = process.pid();
        self.meta.insert("pid".into(), pid.into());
        if !command.env_set.is_empty() {
            let env: Map<String, Value> = command
                .env_set
                .iter()
                .map(|(key, value)| {
                    (
                        key.to_string_lossy().into_owned(),
                        value.to_string_lossy().into(),
                    )
                })
                .collect();
            self.meta.insert("entorno".into(), env.into());
        }
        write_meta(self.meta_path, &self.meta)?;
        self.record(|history, assignment| {
            history.update_assignment_pid(assignment.id, pid.into())
        })?;
        process.write_stdin(input)?;
        let exit = thread::scope(|scope| {
            let (stop, stopped) = mpsc::channel::<()>();
            if let Some(sink) = self.progress {
                let run = self.observed_run(None);
                let (adapter, io, provider, request) =
                    (self.adapter, self.io, self.provider, self.request);
                scope.spawn(move || {
                    Progress::new(adapter, io, &run, provider, request, sink).follow(&stopped);
                });
            }
            let exit = process.wait_until(deadline, || Ok(marker.exists()));
            drop(stop);
            exit
        })?;
        let elapsed = started.elapsed();
        let finished = now();
        let exit_code = exit.status.and_then(exit_code);
        let state = match exit.reason {
            StopReason::TimedOut => WorkerExit::Timeout,
            StopReason::Cancelled => WorkerExit::Cancelado,
            StopReason::Exited if exit_code == Some(0) => WorkerExit::Terminado,
            StopReason::Exited => WorkerExit::Fallido,
        };
        self.meta.insert("fin".into(), iso(finished).into());
        self.meta.insert(
            "duracion_s".into(),
            round_half_even(elapsed.as_secs_f64(), 1).into(),
        );
        self.meta.insert("codigo_salida".into(), exit_code.into());
        self.meta.insert("estado".into(), json!(state));
        if let Some(report) = &self.request.report {
            self.meta
                .insert("salida_existe".into(), report.exists().into());
        }
        remove_marker(&marker)?;
        write_meta(self.meta_path, &self.meta)?;
        self.conclude(state)
    }

    fn conclude(&mut self, state: WorkerExit) -> Result<(), LaunchError> {
        let mut outcome = WorkerOutcome { state, cause: None };
        let run = self.observed_run(Some(outcome.clone()));
        let metadata = self
            .adapter
            .metadata(&run, self.io)
            .unwrap_or_else(|error| {
                Some(SessionMetadata(Map::from_iter([(
                    "error".into(),
                    error.to_string().into(),
                )])))
            })
            .filter(|metadata| !metadata.0.is_empty());
        if let Some(metadata) = &metadata {
            self.meta
                .insert("metadatos".into(), metadata.0.clone().into());
        }
        let report = self
            .adapter
            .final_report(&run, self.io)
            .ok()
            .flatten()
            .filter(|text| !text.is_empty());
        if !matches!(state, WorkerExit::Timeout | WorkerExit::Cancelado)
            && let Some(classified) =
                self.adapter
                    .classify_result(&outcome, metadata.as_ref(), report.as_deref())
        {
            outcome = classified;
        }
        if outcome.state == WorkerExit::Timeout && outcome.cause.is_none() {
            outcome.cause = Some(TIMEOUT_CAUSE.into());
        }
        self.meta.insert("estado".into(), json!(outcome.state));
        if let Some(cause) = &outcome.cause {
            self.meta
                .insert("causa_fallo".into(), cause.as_str().into());
        }
        if let Some(path) = &self.request.report
            && !path.exists()
            && let Some(text) = &report
        {
            fs::write(path, python_text_mode(text))?;
            self.meta.insert("salida_existe".into(), true.into());
            self.meta
                .insert("salida_origen".into(), REPORT_ORIGIN.into());
        }
        if let Some(id) = self
            .assignment
            .as_ref()
            .map(|(assignment, _)| assignment.id)
        {
            let closure = [
                "estado",
                "causa_fallo",
                "codigo_salida",
                "duracion_s",
                "fin",
            ]
            .into_iter()
            .map(|key| {
                let value = self.meta.get(key).cloned().unwrap_or(Value::Null);
                (key.to_owned(), value)
            })
            .collect();
            if self.record(|history, assignment| {
                history.close_assignment(&id.into(), &closure, assignment.causes)
            })? {
                self.meta.insert("asignacion_id".into(), id.into());
            }
        }
        write_meta(self.meta_path, &self.meta)?;
        Ok(())
    }

    fn observed_run(&self, outcome: Option<WorkerOutcome>) -> ObservedRun {
        ObservedRun {
            integration: self.integration.into(),
            session_id: None,
            cwd: self.request.project.clone(),
            started_at: self.started_at,
            stdout: self.stdout.clone(),
            stderr: self.stderr.clone(),
            report: self.request.report.clone(),
            outcome,
        }
    }
}

fn remove_marker(marker: &Path) -> io::Result<()> {
    match fs::remove_file(marker) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn rejected(error: io::Error) -> LaunchError {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidInput => {
            LaunchError::Rejected(error.to_string())
        }
        _ => error.into(),
    }
}

#[cfg(windows)]
fn exit_code(status: ExitStatus) -> Option<i64> {
    status.code().map(|code| code.cast_unsigned().into())
}

#[cfg(unix)]
fn exit_code(status: ExitStatus) -> Option<i64> {
    use std::os::unix::process::ExitStatusExt;

    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .map(Into::into)
}
