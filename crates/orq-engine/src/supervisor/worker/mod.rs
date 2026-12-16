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
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use orq_core::config::Integration;
use orq_core::python::python_text_mode;
use orq_core::rounding::round_half_even;
use rusqlite::types::Value as SqlValue;
use serde_json::{Map, Value, json};

pub use progress::{ProgressSink, one_line};

use self::legacy::{iso, now, path_text, read_briefs, suffixed, write_meta};
use self::progress::Progress;
use super::process::{CommandSpec, StopReason, resolve_executable, spawn_files, validate_argv};
use crate::providers::{
    AdapterError, LaunchRequest, LaunchSpec, ObservedRun, ProviderAdapter, ProviderIo, QUOTA_CAUSE,
    SessionMetadata, WorkerExit, WorkerOutcome, error_text, quota_reset,
};
use crate::store::config::ConfigStoreError;
use crate::store::legacy::{History, HistoryError, normalized_tokens};
use crate::store::paths::DataRoot;
use crate::store::portable;

const REPORT_ORIGIN: &str = "último mensaje del trabajador";
const INFRASTRUCTURE_CAUSE: &str = "infraestructura";
const ERROR_DETAIL_CHARS: usize = 300;
const CLOSE_KEYS: [&str; 5] = [
    "estado",
    "causa_fallo",
    "codigo_salida",
    "duracion_s",
    "fin",
];
const MERGED_METRICS: [&str; 2] = ["aviso", "reset_cuota"];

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
        let _lock = (self.history == root.history())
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
    Io(ConfigStoreError),
}

fn access(path: &Path) -> impl Fn(io::Error) -> LaunchError + '_ {
    move |source| {
        LaunchError::Io(ConfigStoreError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}

fn cancel_marker(meta: &Path) -> PathBuf {
    meta.with_extension("cancelar")
}

pub fn cancel(meta: &Path) -> io::Result<Value> {
    fs::write(cancel_marker(meta), "cancelar")?;
    Ok(json!({"solicitado": true, "meta": meta.display().to_string()}))
}

pub fn launch(launch: WorkerLaunch<'_>) -> Result<LaunchOutcome, LaunchError> {
    let (assignment, data_root) = (launch.assignment, launch.data_root);
    let mut spawned = false;
    start(launch, &mut spawned).inspect_err(|_| {
        if let Some(assignment) = assignment.filter(|_| !spawned) {
            let _ = close_unstarted(&assignment, data_root);
        }
    })
}

fn start(launch: WorkerLaunch<'_>, spawned: &mut bool) -> Result<LaunchOutcome, LaunchError> {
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
    let brief = read_briefs(&request.briefs)?;
    let combined = meta_path.with_extension("brief.md");
    if by_file {
        request.brief_ref = Some(std::path::absolute(&combined).map_err(access(&combined))?);
    }
    let spec = adapter.command(integration, &request, io)?;
    let LaunchSpec::Process(process) = &spec else {
        return Err(LaunchError::Native);
    };
    let executable = resolve_executable(&process.executable)
        .map_err(rejected(Path::new(&process.executable)))?;
    let input = adapter.input(&spec, &brief)?;
    validate_argv(&executable, &process.args).map_err(rejected(&executable))?;
    for dir in [
        meta_path.parent(),
        request.report.as_deref().and_then(Path::parent),
        request.scratch.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|dir| !dir.as_os_str().is_empty())
    {
        fs::create_dir_all(dir).map_err(access(dir))?;
    }
    if by_file {
        fs::write(&combined, &brief).map_err(access(&combined))?;
    }
    resources::materialize(data_root, &process.resources)?;

    let started = Instant::now();
    let report_before = request
        .report
        .as_ref()
        .and_then(|path| fs::metadata(path).ok())
        .and_then(|metadata| metadata.modified().ok());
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
        report_before,
        stdout,
        stderr,
        meta,
    };
    worker.supervise(&command, input, started, deadline, spawned)?;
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
    report_before: Option<SystemTime>,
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
        spawned: &mut bool,
    ) -> Result<(), LaunchError> {
        let marker = cancel_marker(self.meta_path);
        remove_marker(&marker)?;
        let at_executable = access(&command.executable);
        let mut process = spawn_files(
            command,
            File::create(&self.stdout).map_err(access(&self.stdout))?,
            File::create(&self.stderr).map_err(access(&self.stderr))?,
        )
        .map_err(&at_executable)?;
        *spawned = true;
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
        process.write_stdin(input).map_err(&at_executable)?;
        let exit = thread::scope(|scope| {
            let (stop, stopped) = mpsc::channel::<()>();
            let follower = self.progress.map(|sink| {
                let run = self.observed_run(None);
                let (adapter, io, provider, request) =
                    (self.adapter, self.io, self.provider, self.request);
                scope.spawn(move || {
                    Progress::new(adapter, io, &run, provider, request, started, sink)
                        .follow(&stopped);
                })
            });
            let exit = process.wait_until(deadline, || Ok(marker.exists()));
            drop(stop);
            if let Some(follower) = follower {
                let _ = follower.join();
            }
            exit
        })
        .map_err(&at_executable)?;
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
        let concluded = write_meta(self.meta_path, &self.meta)
            .and_then(|()| self.conclude(state, exit_code, finished));
        concluded.and(remove_marker(&marker))
    }

    fn conclude(
        &mut self,
        state: WorkerExit,
        exit_code: Option<i64>,
        finished: DateTime<Utc>,
    ) -> Result<(), LaunchError> {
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
        if matches!(outcome.state, WorkerExit::Timeout | WorkerExit::Cancelado)
            && outcome.cause.is_none()
        {
            outcome.cause = Some(INFRASTRUCTURE_CAUSE.into());
        }
        if outcome.state == WorkerExit::Fallido
            && outcome.cause.is_none()
            && is_external_termination(exit_code)
        {
            outcome.cause = Some(INFRASTRUCTURE_CAUSE.into());
        }
        let mut warning = None;
        if outcome.state == WorkerExit::Fallido
            && outcome.cause.as_deref() == Some(QUOTA_CAUSE)
            && self.delivered()
        {
            outcome = WorkerOutcome {
                state: WorkerExit::Terminado,
                cause: None,
            };
            warning = Some(QUOTA_CAUSE);
        }
        self.meta.insert("estado".into(), json!(outcome.state));
        if let Some(cause) = &outcome.cause {
            self.meta
                .insert("causa_fallo".into(), cause.as_str().into());
        }
        if let Some(warning) = warning {
            self.meta.insert("aviso".into(), warning.into());
        }
        let error = error_text(metadata.as_ref());
        if let Some(detail) = error
            .as_deref()
            .map(|error| one_line(error, ERROR_DETAIL_CHARS))
            .filter(|detail| !detail.is_empty())
        {
            self.meta.insert("detalle_error".into(), detail.into());
        }
        if outcome.cause.as_deref().or(warning) == Some(QUOTA_CAUSE)
            && let Some(reset) = error
                .as_deref()
                .and_then(|error| quota_reset(error, finished))
        {
            self.meta.insert("reset_cuota".into(), iso(reset).into());
        }
        let written = self.write_report(report.as_deref());
        self.close()?;
        write_meta(self.meta_path, &self.meta)?;
        written
    }

    fn delivered(&self) -> bool {
        self.request
            .report
            .as_ref()
            .and_then(|path| fs::metadata(path).ok())
            .filter(|metadata| metadata.is_file() && metadata.len() > 0)
            .and_then(|metadata| metadata.modified().ok())
            .is_some_and(|modified| self.report_before.is_none_or(|before| modified > before))
    }

    fn write_report(&mut self, report: Option<&str>) -> Result<(), LaunchError> {
        if let Some(path) = &self.request.report
            && !path.exists()
            && let Some(text) = report
        {
            fs::write(path, python_text_mode(text)).map_err(access(path))?;
            self.meta.insert("salida_existe".into(), true.into());
            self.meta
                .insert("salida_origen".into(), REPORT_ORIGIN.into());
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), LaunchError> {
        let Some(id) = self
            .assignment
            .as_ref()
            .map(|(assignment, _)| assignment.id)
        else {
            return Ok(());
        };
        let outcome = CLOSE_KEYS.into_iter().map(|key| {
            let value = self.meta.get(key).cloned().unwrap_or(Value::Null);
            (key.to_owned(), value)
        });
        let merged = MERGED_METRICS.into_iter().filter_map(|key| {
            self.meta
                .get(key)
                .map(|value| (key.to_owned(), value.clone()))
        });
        let tokens = self
            .meta
            .get("metadatos")
            .and_then(|metadata| metadata.get("tokens"))
            .and_then(|tokens| normalized_tokens(tokens).ok())
            .map(|tokens| ("tokens".to_owned(), tokens));
        let closure = outcome.chain(merged).chain(tokens).collect();
        if self.record(|history, assignment| {
            history.close_assignment(&id.into(), &closure, assignment.causes)
        })? {
            self.meta.insert("asignacion_id".into(), id.into());
        }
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

fn remove_marker(marker: &Path) -> Result<(), LaunchError> {
    match fs::remove_file(marker) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(access(marker)(error)),
        _ => Ok(()),
    }
}

fn rejected(path: &Path) -> impl Fn(io::Error) -> LaunchError + '_ {
    move |error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidInput => {
            LaunchError::Rejected(error.to_string())
        }
        _ => access(path)(error),
    }
}

fn is_external_termination(exit_code: Option<i64>) -> bool {
    matches!(exit_code, Some(code) if code < 0 || code == 0xFFFF_FFFF || code == 0xC000_013A)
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
