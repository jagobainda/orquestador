mod assignment;
mod files;
mod outcome;
mod progress;
mod resources;
mod tail;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use orq_core::config::Integration;
use orq_core::rounding::round_to;
use orq_core::secrets::redact_secrets;
use orq_core::time::utc_seconds;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub use assignment::{Assignment, close_unstarted};
pub use progress::{ProgressSink, one_line};

use self::assignment::Tracked;
use self::files::{now, path_text, read_briefs, suffixed, write_meta};
use self::outcome::{classify, exit_code, exit_state};
use self::progress::Progress;
use super::process::{CommandSpec, FileProcess, resolve_executable, spawn_files, validate_argv};
use crate::providers::{
    AdapterError, LaunchRequest, LaunchSpec, ObservedRun, ProviderAdapter, ProviderIo, QUOTA_CAUSE,
    SessionMetadata, WorkerExit, WorkerOutcome, error_text, quota_reset,
};
use crate::store::config::ConfigStoreError;
use crate::store::history::HistoryError;
use crate::store::paths::DataRoot;

const REPORT_ORIGIN: &str = "último mensaje del trabajador";
const ERROR_DETAIL_CHARS: usize = 300;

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

#[derive(Debug)]
pub struct LaunchOutcome {
    pub meta: Map<String, Value>,
    pub history_warning: Option<String>,
}

impl LaunchOutcome {
    pub fn completed(&self) -> bool {
        self.meta
            .get("estado")
            .and_then(|state| WorkerExit::deserialize(state).ok())
            == Some(WorkerExit::Terminado)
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
    let unstarted = |error| {
        if let Some(assignment) = &assignment {
            let _ = close_unstarted(assignment, data_root);
        }
        error
    };
    let mut worker = prepare(launch).map_err(unstarted)?;
    let process = worker.spawn().map_err(unstarted)?;
    worker.supervise(process)?;
    Ok(LaunchOutcome {
        meta: worker.meta,
        history_warning: worker.assignment.warning,
    })
}

fn prepare(launch: WorkerLaunch<'_>) -> Result<Worker<'_>, LaunchError> {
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
    let assignment = Tracked::open(assignment, data_root)?;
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
        ("inicio".into(), utc_seconds(started_at).into()),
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

    Ok(Worker {
        adapter,
        io,
        integration: &integration.adaptador,
        provider,
        progress,
        request,
        meta_path,
        command,
        input,
        assignment,
        started,
        deadline,
        started_at,
        report_before,
        stdout,
        stderr,
        meta,
    })
}

struct Worker<'a> {
    adapter: &'a dyn ProviderAdapter,
    io: &'a ProviderIo,
    integration: &'a str,
    provider: &'a str,
    progress: Option<ProgressSink<'a>>,
    request: LaunchRequest,
    meta_path: PathBuf,
    command: CommandSpec,
    input: Vec<u8>,
    assignment: Tracked<'a>,
    started: Instant,
    deadline: Instant,
    started_at: DateTime<Utc>,
    report_before: Option<SystemTime>,
    stdout: PathBuf,
    stderr: PathBuf,
    meta: Map<String, Value>,
}

impl Worker<'_> {
    fn spawn(&self) -> Result<FileProcess, LaunchError> {
        remove_marker(&cancel_marker(&self.meta_path))?;
        spawn_files(
            &self.command,
            File::create(&self.stdout).map_err(access(&self.stdout))?,
            File::create(&self.stderr).map_err(access(&self.stderr))?,
        )
        .map_err(access(&self.command.executable))
    }

    fn supervise(&mut self, mut process: FileProcess) -> Result<(), LaunchError> {
        let marker = cancel_marker(&self.meta_path);
        let pid = process.pid();
        self.meta.insert("pid".into(), pid.into());
        if !self.command.env_set.is_empty() {
            let env: Map<String, Value> = self
                .command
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
        write_meta(&self.meta_path, &self.meta)?;
        self.assignment.record_pid(pid)?;
        process
            .write_stdin(std::mem::take(&mut self.input))
            .map_err(access(&self.command.executable))?;
        let (started, deadline) = (self.started, self.deadline);
        let exit = thread::scope(|scope| {
            let (stop, stopped) = mpsc::channel::<()>();
            let follower = self.progress.map(|sink| {
                let run = self.observed_run(None);
                let (adapter, io, provider, request) =
                    (self.adapter, self.io, self.provider, &self.request);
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
        .map_err(access(&self.command.executable))?;
        let elapsed = started.elapsed();
        let finished = now();
        let exit_code = exit.status.and_then(exit_code);
        let state = exit_state(exit.reason, exit_code);
        self.meta.insert("fin".into(), utc_seconds(finished).into());
        self.meta.insert(
            "duracion_s".into(),
            round_to(elapsed.as_secs_f64(), 1).into(),
        );
        self.meta.insert("codigo_salida".into(), exit_code.into());
        self.meta.insert("estado".into(), json!(state));
        if let Some(report) = &self.request.report {
            self.meta
                .insert("salida_existe".into(), report.exists().into());
        }
        let concluded = write_meta(&self.meta_path, &self.meta)
            .and_then(|()| self.conclude(state, exit_code, finished));
        concluded.and(remove_marker(&marker))
    }

    fn conclude(
        &mut self,
        state: WorkerExit,
        exit_code: Option<i64>,
        finished: DateTime<Utc>,
    ) -> Result<(), LaunchError> {
        let observed = WorkerOutcome { state, cause: None };
        let run = self.observed_run(Some(observed.clone()));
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
        let published = metadata.clone().map(|mut metadata| {
            if let Some(error) = metadata.0.get_mut("error") {
                redact_value(error);
            }
            metadata
        });
        if let Some(published) = &published {
            self.meta
                .insert("metadatos".into(), published.0.clone().into());
        }
        let report = self
            .adapter
            .final_report(&run, self.io)
            .ok()
            .flatten()
            .filter(|text| !text.is_empty());
        let verdict = self
            .adapter
            .classify_result(&observed, metadata.as_ref(), report.as_deref());
        let (outcome, warning) = classify(state, exit_code, verdict, self.delivered());
        self.meta.insert("estado".into(), json!(outcome.state));
        if let Some(cause) = &outcome.cause {
            self.meta
                .insert("causa_fallo".into(), cause.as_str().into());
        }
        if let Some(warning) = warning {
            self.meta.insert("aviso".into(), warning.into());
        }
        if let Some(detail) = error_text(published.as_ref())
            .map(|error| one_line(&error, ERROR_DETAIL_CHARS))
            .filter(|detail| !detail.is_empty())
        {
            self.meta.insert("detalle_error".into(), detail.into());
        }
        if outcome.cause.as_deref().or(warning) == Some(QUOTA_CAUSE)
            && let Some(reset) =
                error_text(metadata.as_ref()).and_then(|error| quota_reset(&error, finished))
        {
            self.meta
                .insert("reset_cuota".into(), utc_seconds(reset).into());
        }
        let written = self.write_report(report.as_deref());
        self.assignment.close(&mut self.meta)?;
        write_meta(&self.meta_path, &self.meta)?;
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
            fs::write(path, text).map_err(access(path))?;
            self.meta.insert("salida_existe".into(), true.into());
            self.meta
                .insert("salida_origen".into(), REPORT_ORIGIN.into());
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

fn redact_value(value: &mut Value) {
    match value {
        Value::String(text) => *text = redact_secrets(text).into_owned(),
        Value::Array(items) => items.iter_mut().for_each(redact_value),
        Value::Object(fields) => {
            let mut redacted = Map::with_capacity(fields.len());
            for (key, mut field) in std::mem::take(fields) {
                redact_value(&mut field);
                let base = redact_secrets(&key).into_owned();
                let mut key = base.clone();
                let mut copy = 1;
                while redacted.contains_key(&key) {
                    copy += 1;
                    key = format!("{base}#{copy}");
                }
                redacted.insert(key, field);
            }
            *fields = redacted;
        }
        _ => {}
    }
}
