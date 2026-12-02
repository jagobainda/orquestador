pub mod transcript;
mod web;

#[cfg(test)]
mod provider_contract_kimi;

use std::path::Path;

use chrono::SecondsFormat;
use orq_core::config::Integration;
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use serde_json::{Map, Value, json};

use self::web::python_text;
use super::{
    AdapterError, Availability, CatalogModel, LaunchRequest, LaunchSpec, ObservedEvent,
    ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo, ProviderResource,
    QuotaSnapshot, SessionMetadata, StdinKind, TranscriptContext, TranscriptRecord,
    TranscriptSource, probe_version,
};

pub struct Adapter;

const QUOTA_SOURCE: &str = "kimi-usages";
const USAGE_PATH: &str = "/api/v1/oauth/usage";
const MODELS_PATH: &str = "/api/v1/models";
const REVIEWER: (&str, &[u8]) = (
    "kimi-revisor.md",
    include_bytes!("resources/kimi-revisor.md"),
);
const WORKER: (&str, &[u8]) = (
    "kimi-trabajador.md",
    include_bytes!("resources/kimi-trabajador.md"),
);

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "kimi",
    name: "Kimi",
    color: "#5B5BD6",
    icon: "☾",
    integrations: &[IntegrationDescriptor {
        id: "kimi-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["kimi"],
        features: &[
            ProviderFeature::Catalog,
            ProviderFeature::SessionMetadata,
            ProviderFeature::FinalReport,
        ],
        quota_source: Some(QUOTA_SOURCE),
        brief_by_file: true,
    }],
};

fn executable(integration: &Integration) -> Result<String, AdapterError> {
    integration.ejecutable.clone().ok_or_else(|| {
        AdapterError::InvalidRequest(format!(
            "la integración {} no declara 'ejecutable'",
            integration.adaptador
        ))
    })
}

fn utf8(path: &Path) -> Result<String, AdapterError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| AdapterError::InvalidRequest("ruta no UTF-8".into()))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

fn process_spec(
    integration: &Integration,
    request: &LaunchRequest,
) -> Result<ProcessSpec, AdapterError> {
    let brief = request
        .brief_ref
        .as_deref()
        .filter(|brief| brief.is_absolute())
        .ok_or_else(|| {
            AdapterError::InvalidRequest(
                "kimi ignora stdin: hace falta brief_ref con la ruta absoluta del brief".into(),
            )
        })?;
    let (file, bytes) = if request.read_only { REVIEWER } else { WORKER };
    let profile = ProviderResource {
        path: request
            .resources_dir
            .join(env!("CARGO_PKG_VERSION"))
            .join(DESCRIPTOR.id)
            .join(file),
        bytes,
    };
    let mut args = vec![
        "-p".to_string(),
        format!("Lee el encargo completo en {} y ejecutalo.", utf8(brief)?),
        "-m".into(),
        request.model.clone(),
        "--output-format".into(),
        "stream-json".into(),
        "--agent-file".into(),
        utf8(&profile.path)?,
    ];
    for dir in request.scratch.iter().chain(&request.extra_dirs) {
        if !dir.as_os_str().is_empty() {
            args.extend(["--add-dir".into(), utf8(dir)?]);
        }
    }
    let mut env = vec![("KIMI_DISABLE_CRON".to_string(), "1".to_string())];
    if let Some(effort) = request.effort.as_ref().filter(|effort| !effort.is_empty()) {
        env.push(("KIMI_MODEL_THINKING_EFFORT".into(), effort.clone()));
    }
    Ok(ProcessSpec {
        executable: executable(integration)?,
        args,
        env,
        stdin: StdinKind::Empty,
        brief_by_file: true,
        resources: vec![profile],
    })
}

fn round1(value: f64) -> f64 {
    format!("{value:.1}").parse().unwrap_or(value)
}

fn usage(result: Result<Value, AdapterError>, observed_at: String) -> QuotaSnapshot {
    let mut snapshot = QuotaSnapshot {
        provider: DESCRIPTOR.id.into(),
        source: QUOTA_SOURCE.into(),
        observed_at,
        meters: Vec::new(),
        warnings: Vec::new(),
        extra_usage: None,
    };
    let data = match result {
        Ok(data) => data,
        Err(error) => {
            snapshot.warnings.push(format!(
                "cuota de Kimi no disponible ({error}): desconocida, no libre"
            ));
            return snapshot;
        }
    };
    if data["kind"] != "ok" {
        snapshot.warnings.push(format!(
            "Kimi devolvió kind={}: cuota desconocida",
            python_text(&data["kind"])
        ));
        return snapshot;
    }
    let quota = &data["quota"];
    for (id, window) in quota["usages"].as_object().into_iter().flatten() {
        let Some(ratio) = window["usedRatio"].as_f64() else {
            continue;
        };
        let used = round1(ratio.clamp(0.0, 1.0) * 100.0);
        if let Value::Object(meter) = json!({
            "id": id,
            "limit_id": DESCRIPTOR.id,
            "duracion_min": null,
            "consumido_pct": used,
            "restante_pct": round1(100.0 - used),
            "reset": window["resetAt"],
            "bloqueado": used >= 100.0,
        }) {
            snapshot.meters.push(meter);
        }
    }
    if truthy(&quota["extraUsage"]) {
        snapshot.extra_usage = Some(Map::from_iter([(
            "nota".into(),
            json!("saldo adicional: presupuesto distinto, no es cuota incluida"),
        )]));
    }
    if snapshot.meters.is_empty() {
        snapshot
            .warnings
            .push("respuesta de uso de Kimi sin ventanas reconocibles: cuota desconocida".into());
    }
    snapshot
}

fn models(data: &Value) -> Vec<CatalogModel> {
    data["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model["model"].as_str().filter(|id| !id.is_empty())?;
            Some(CatalogModel {
                id: id.into(),
                name: model["display_name"].as_str().unwrap_or(id).into(),
                efforts: model["support_efforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|effort| effort.as_str().map(str::to_owned))
                    .collect(),
                is_default: None,
                default_effort: model["default_effort"].as_str().map(str::to_owned),
            })
        })
        .collect()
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
        let executable = executable(integration)?;
        let data = web::get(executable, web::free_port()?, io, MODELS_PATH)?;
        Ok(Some(models(&data)))
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        _io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        process_spec(integration, request).map(LaunchSpec::Process)
    }

    fn input(&self, launch: &LaunchSpec, _brief: &str) -> Result<Vec<u8>, AdapterError> {
        match launch {
            LaunchSpec::Process(_) => Ok(Vec::new()),
            LaunchSpec::Native(_) => Err(AdapterError::Unsupported),
        }
    }

    fn quota(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        let executable = executable(integration)?;
        let observed_at = io
            .environment
            .now()
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        let result = web::free_port().and_then(|port| web::get(executable, port, io, USAGE_PATH));
        Ok(Some(usage(result, observed_at)))
    }

    fn metadata(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<SessionMetadata>, AdapterError> {
        transcript::session_metadata(run, io)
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
        transcript::sources(run, io)
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        Ok(transcript::normalize(record, context))
    }
}
