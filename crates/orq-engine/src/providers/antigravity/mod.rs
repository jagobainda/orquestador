pub mod transcript;

#[cfg(test)]
mod provider_contract_antigravity;

use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::LazyLock;
use std::time::Duration;

use orq_core::config::{Integration, MODEL};
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use orq_core::rounding::round_to;
use orq_core::text::{non_empty_str, value_text};
use orq_core::time::utc_seconds;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::{
    AdapterError, Availability, CatalogModel, CommandRequest, LaunchRequest, LaunchSpec,
    ObservedEvent, ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo,
    ProviderResource, QUOTA_CAUSE, QuotaSnapshot, SessionMetadata, StdinKind, TranscriptContext,
    TranscriptRecord, TranscriptSource, UNSTARTED_WINDOW, WorkerExit, WorkerOutcome,
    append_add_dirs, decode_trimmed, error_text, executable, is_quota_error, json_lines,
    probe_version, skill_dirs, utf8,
};

pub struct Adapter;

const QUOTA_SOURCE: &str = "antigravity-usage";
const QUOTA_ARGS: [&str; 4] = ["-p", "/usage", "--output-format", "json"];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const SYSROOT_TIMEOUT: Duration = Duration::from_secs(5);
const DETAIL_CHARS: usize = 300;
const UNKNOWN_QUOTA: &str = "tratar la cuota como desconocida, no como libre";
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const REVIEWER: (&str, &[u8]) = (
    "agy-revisor.json",
    include_bytes!("resources/agy-revisor.json"),
);
const WORKER: (&str, &[u8]) = (
    "agy-trabajador.json",
    include_bytes!("resources/agy-trabajador.json"),
);
const UNSANDBOXED_WORKER: (&str, &[u8]) = (
    "agy-sin-sandbox.json",
    include_bytes!("resources/agy-sin-sandbox.json"),
);

static EFFORT_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-(low|medium|high|xhigh|max)$").unwrap());
static EFFORT_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s+\((Low|Medium|High|XHigh|Max)\)$").unwrap());
static PERMISSION_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(required the ["']?\w+["']? permission|permission denied)"#).unwrap()
});
static NOT_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "antigravity",
    name: "Antigravity",
    color: "#2F7D4F",
    icon: "△",
    integrations: &[IntegrationDescriptor {
        id: "antigravity-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["agy"],
        features: &[
            ProviderFeature::Catalog,
            ProviderFeature::SessionMetadata,
            ProviderFeature::ResultClassification,
            ProviderFeature::FinalReport,
        ],
        quota_source: Some(QUOTA_SOURCE),
        brief_by_file: false,
    }],
};

fn resource(request: &LaunchRequest, (file, bytes): (&str, &'static [u8])) -> ProviderResource {
    ProviderResource {
        path: request
            .resources_dir
            .join(env!("CARGO_PKG_VERSION"))
            .join(DESCRIPTOR.id)
            .join(file),
        bytes,
    }
}

fn process_spec(
    integration: &Integration,
    request: &LaunchRequest,
    io: &ProviderIo,
) -> Result<ProcessSpec, AdapterError> {
    let mut args = [
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--model",
    ]
    .map(String::from)
    .to_vec();
    args.push(request.model.clone());
    if let Some(effort) = request.effort.as_ref().filter(|effort| !effort.is_empty()) {
        args.extend(["--effort".into(), effort.clone()]);
    }
    let mut resources = Vec::new();
    if request.read_only {
        resources.push(resource(request, REVIEWER));
    } else if request.unsandboxed_authorized {
        args.push("--dangerously-skip-permissions".into());
        resources.push(resource(request, UNSANDBOXED_WORKER));
    } else {
        args.extend(["--mode", "accept-edits", "--sandbox"].map(String::from));
        resources.push(resource(request, WORKER));
    }
    for settings in &resources {
        args.extend(["--settings".into(), utf8(&settings.path)?]);
    }
    args.push("--disable-slash-commands".into());
    let mut automatic_dirs = skill_dirs(io);
    if request.read_only && io.files.is_file(&request.project.join("Cargo.toml")) {
        automatic_dirs.extend(
            rust_sysroot(&request.project, io)
                .and_then(|root| source_dir(&root, "lib/rustlib/src", io)),
        );
        automatic_dirs
            .extend(cargo_home(io).and_then(|root| source_dir(&root, "registry/src", io)));
    }
    append_add_dirs(
        &mut args,
        request.scratch.as_ref(),
        &automatic_dirs,
        &request.extra_dirs,
    )?;
    Ok(ProcessSpec {
        executable: executable(integration)?,
        args,
        env: Vec::new(),
        stdin: StdinKind::StreamJson,
        brief_by_file: false,
        resources,
    })
}

fn rust_sysroot(project: &Path, io: &ProviderIo) -> Option<PathBuf> {
    let output = io
        .commands
        .run(&CommandRequest {
            executable: "rustc".into(),
            args: vec!["--print".into(), "sysroot".into()],
            stdin: None,
            timeout: SYSROOT_TIMEOUT,
            cwd: Some(project.to_owned()),
            env: vec![("RUSTUP_AUTO_INSTALL".into(), "0".into())],
        })
        .ok()?;
    let path = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    (output.exit_code == Some(0)).then(|| PathBuf::from(path))
}

fn cargo_home(io: &ProviderIo) -> Option<PathBuf> {
    io.environment
        .var("CARGO_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| io.environment.home().map(|home| home.join(".cargo")))
}

fn source_dir(root: &Path, relative: &str, io: &ProviderIo) -> Option<PathBuf> {
    if !local_absolute(root) {
        return None;
    }
    let relative = Path::new(relative);
    let root: PathBuf = root.components().collect();
    let mut path = root.clone();
    path.extend(relative);
    path.to_str()?;
    let mut expected = io.files.canonicalize(&root)?;
    if !local_absolute(&expected) {
        return None;
    }
    expected.extend(relative);
    (io.files.canonicalize(&path)? == expected && io.files.is_dir(&path)).then_some(path)
}

fn local_absolute(path: &Path) -> bool {
    path.is_absolute()
        && !path.as_os_str().as_encoded_bytes().starts_with(b"//")
        && path.components().all(|component| match component {
            Component::Prefix(prefix) => {
                matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            }
            Component::ParentDir => false,
            _ => true,
        })
}

fn stream_input(brief: &str) -> Vec<u8> {
    format!(
        "{{\"event\": \"user\", \"message\": {{\"content\": {}}}}}\n",
        Value::from(brief)
    )
    .into_bytes()
}

fn snapshot(observed_at: String) -> QuotaSnapshot {
    QuotaSnapshot {
        provider: DESCRIPTOR.id.into(),
        source: QUOTA_SOURCE.into(),
        observed_at,
        meters: Vec::new(),
        warnings: Vec::new(),
        extra_usage: None,
    }
}

fn slug(name: &str) -> String {
    let lower = name.to_lowercase();
    let slug = NOT_SLUG.replace_all(&lower, "-");
    match slug.trim_matches('-') {
        "" => DESCRIPTOR.id.into(),
        slug => slug.into(),
    }
}

fn window_minutes(window: &Value) -> Value {
    match window.as_str() {
        Some("5h") => json!(300),
        Some("weekly") => json!(10080),
        _ => Value::Null,
    }
}

fn meter(name: &Value, limit_id: &str, bucket: &Value) -> Option<Map<String, Value>> {
    let fraction = bucket["remaining_fraction"].as_f64()?;
    let remaining = round_to(fraction.clamp(0.0, 1.0) * 100.0, 1);
    let window = &bucket["window"];
    let id = match non_empty_str(&bucket["id"]) {
        Some(id) => id.to_owned(),
        None if window.is_null() || window == "" => format!("{limit_id}:ventana"),
        None => format!("{limit_id}:{}", value_text(window)),
    };
    let mut meter = json!({
        "id": id,
        "limit_id": limit_id,
        "nombre": non_empty_str(name),
        "duracion_min": window_minutes(window),
        "consumido_pct": round_to(100.0 - remaining, 1),
        "restante_pct": remaining,
        "reset": bucket["reset_time"],
        "bloqueado": remaining <= 0.0,
    })
    .as_object()?
    .clone();
    Adapter.annotate_quota_window(&mut meter);
    Some(meter)
}

fn parse_usage(stdout: &str, observed_at: String) -> QuotaSnapshot {
    let mut snapshot = snapshot(observed_at);
    let envelope = json_lines(stdout).rfind(|entry| {
        entry
            .as_object()
            .is_some_and(|fields| fields.contains_key("command") || fields.contains_key("status"))
    });
    let Some(envelope) = envelope else {
        snapshot.warnings.push(format!(
            "sin respuesta JSON de agy -p /usage: {UNKNOWN_QUOTA}"
        ));
        return snapshot;
    };
    if envelope["status"] != "SUCCESS" {
        snapshot.warnings.push(format!(
            "agy -p /usage devolvió status={}: cuota desconocida",
            value_text(&envelope["status"])
        ));
        return snapshot;
    }
    let command = &envelope["command"];
    let groups = if command["name"] == "usage" {
        &command["data"]["groups"]
    } else {
        &Value::Null
    };
    if groups.as_array().is_none_or(|groups| groups.is_empty()) {
        snapshot
            .warnings
            .push("sin grupos de cuota en agy -p /usage: no prueba capacidad ilimitada".into());
        return snapshot;
    }
    for group in groups.as_array().into_iter().flatten() {
        let name = &group["name"];
        let limit_id = slug(name.as_str().unwrap_or_default());
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            snapshot.meters.extend(meter(name, &limit_id, bucket));
        }
    }
    if snapshot.meters.is_empty() {
        snapshot.warnings.push(
            "respuesta de uso de Antigravity sin ventanas reconocibles: cuota desconocida".into(),
        );
    }
    snapshot
}

fn parse_models(stdout: &str) -> Vec<CatalogModel> {
    let mut models: Vec<CatalogModel> = Vec::new();
    for line in stdout.lines() {
        let Some((slug, label)) = line.split_once('\t') else {
            continue;
        };
        let (slug, label) = (slug.trim(), label.trim());
        if !MODEL.is_match(slug) {
            continue;
        }
        let (base, effort, name) = match EFFORT_SUFFIX.captures(slug) {
            Some(suffix) => {
                let base = &slug[..suffix.get(0).map_or(slug.len(), |found| found.start())];
                let name = EFFORT_LABEL.replace(label, "");
                let name = match name.trim() {
                    "" => base,
                    name => name,
                }
                .to_owned();
                (base, suffix.get(1).map(|effort| effort.as_str()), name)
            }
            None => (
                slug,
                None,
                if label.is_empty() { slug } else { label }.to_owned(),
            ),
        };
        let index = match models.iter().position(|model| model.id == base) {
            Some(index) => index,
            None => {
                models.push(CatalogModel {
                    id: base.into(),
                    name,
                    efforts: Vec::new(),
                    is_default: None,
                    default_effort: None,
                });
                models.len() - 1
            }
        };
        let efforts = &mut models[index].efforts;
        if let Some(effort) = effort.filter(|effort| !efforts.iter().any(|known| known == effort)) {
            efforts.push(effort.into());
        }
    }
    for model in &mut models {
        model
            .efforts
            .sort_by_key(|effort| EFFORTS.iter().position(|known| known == effort));
    }
    models
}

fn classify(
    outcome: &WorkerOutcome,
    metadata: Option<&SessionMetadata>,
    report: Option<&str>,
) -> Option<WorkerOutcome> {
    if matches!(outcome.state, WorkerExit::Timeout | WorkerExit::Cancelado) {
        return None;
    }
    let field = |key: &str| {
        metadata
            .and_then(|metadata| metadata.0.get(key))
            .unwrap_or(&Value::Null)
    };
    let error = error_text(metadata).unwrap_or_default();
    let empty_report = report.is_none_or(str::is_empty);
    let headless_denial = empty_report && transcript::is_headless_denial(&error);
    let failed = |cause: Option<&str>| {
        Some(WorkerOutcome {
            state: WorkerExit::Fallido,
            cause: cause.map(str::to_owned),
        })
    };
    if !headless_denial && is_quota_error(&error) {
        failed(Some(QUOTA_CAUSE))
    } else if headless_denial
        || !error.is_empty() && PERMISSION_ERROR.is_match(&error)
        || field("acciones_denegadas")
            .as_array()
            .is_some_and(|actions| !actions.is_empty())
            && empty_report
    {
        failed(Some("permisos"))
    } else if field("estado_resultado") == "ERROR" && outcome.state == WorkerExit::Terminado {
        failed(None)
    } else {
        None
    }
}

impl ProviderAdapter for Adapter {
    fn descriptor(&self) -> &'static ProviderDescriptor {
        &DESCRIPTOR
    }

    fn probe(
        &self,
        integration: &Integration,
        _request: &ProbeRequest,
        io: &ProviderIo,
    ) -> Result<Availability, AdapterError> {
        probe_version(integration, io)
    }

    fn catalog(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<Vec<CatalogModel>>, AdapterError> {
        let output = io.commands.run(&CommandRequest {
            executable: executable(integration)?,
            args: vec!["models".into()],
            timeout: COMMAND_TIMEOUT,
            ..CommandRequest::default()
        })?;
        if output.exit_code != Some(0) {
            let code = output.exit_code.map_or_else(
                || "sin código de salida".into(),
                |code| format!("rc {code}"),
            );
            let detail: String = decode_trimmed(&output.stderr)
                .chars()
                .take(DETAIL_CHARS)
                .collect();
            return Err(AdapterError::Unavailable(format!(
                "agy models falló ({code}): {detail}"
            )));
        }
        Ok(Some(parse_models(&decode_trimmed(&output.stdout))))
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        process_spec(integration, request, io).map(LaunchSpec::Process)
    }

    fn input(&self, launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError> {
        match launch {
            LaunchSpec::Process(_) => Ok(stream_input(brief)),
            LaunchSpec::Native(_) => Err(AdapterError::Unsupported),
        }
    }

    fn quota(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        let request = CommandRequest {
            executable: executable(integration)?,
            args: QUOTA_ARGS.map(String::from).to_vec(),
            timeout: COMMAND_TIMEOUT,
            ..CommandRequest::default()
        };
        let observed_at = utc_seconds(io.environment.now());
        match io.commands.run(&request) {
            Ok(output) => Ok(Some(parse_usage(
                &String::from_utf8_lossy(&output.stdout),
                observed_at,
            ))),
            Err(AdapterError::Timeout(detail)) => {
                let mut snapshot = snapshot(observed_at);
                snapshot
                    .warnings
                    .push(format!("agy -p /usage: {detail}; {UNKNOWN_QUOTA}"));
                Ok(Some(snapshot))
            }
            Err(error) => Err(error),
        }
    }

    fn annotate_quota_window(&self, window: &mut Map<String, Value>) {
        if window.get("restante_pct").and_then(Value::as_f64) == Some(100.0)
            && window.get("reset") == Some(&Value::Null)
        {
            window.insert(UNSTARTED_WINDOW.into(), Value::Bool(true));
        }
    }

    fn metadata(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<SessionMetadata>, AdapterError> {
        transcript::session_metadata(run, io)
    }

    fn classify_result(
        &self,
        outcome: &WorkerOutcome,
        metadata: Option<&SessionMetadata>,
        report: Option<&str>,
    ) -> Option<WorkerOutcome> {
        classify(outcome, metadata, report)
    }

    fn final_report(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<String>, AdapterError> {
        transcript::final_report(run, io)
    }

    fn transcript_sources(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        let mut sources = transcript::sources(run);
        sources.extend(transcript::conversation_source(run, io));
        Ok(sources)
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        Ok(transcript::normalize(record, context))
    }
}
