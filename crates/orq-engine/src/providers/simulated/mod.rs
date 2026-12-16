use std::path::Path;

use chrono::SecondsFormat;
use orq_core::config::Integration;
use orq_core::provider::{IntegrationDescriptor, IntegrationKind, ProviderDescriptor};

use super::{
    AdapterError, Availability, LaunchRequest, LaunchSpec, ObservedEvent, ObservedRun,
    ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo, QuotaSnapshot, StdinKind,
    TranscriptContext, TranscriptRecord, TranscriptSource, generic,
};

pub struct Adapter;

pub const GUARD_ENV: &str = "ORQUESTADOR_SIMULADO";
pub const BIN_ENV: &str = "ORQ_SIMULATED_BIN";
pub const QUOTA_ENV: &str = "ORQUESTADOR_SIMULADO_CUOTA";
const QUOTA_SOURCE: &str = "manual";
const QUOTA_FILE_LIMIT: u64 = 1 << 20;
const VERSION: &str = "simulado";

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "simulado",
    name: "Simulado",
    color: "#7A7468",
    icon: "◇",
    integrations: &[IntegrationDescriptor {
        id: "simulado",
        kind: IntegrationKind::Simulado,
        verified: true,
        executables: &["python"],
        features: &[],
        quota_source: Some(QUOTA_SOURCE),
        brief_by_file: false,
    }],
};

fn executable(io: &ProviderIo) -> Result<String, AdapterError> {
    if io.environment.var(GUARD_ENV).as_deref() != Some("1") {
        return Err(AdapterError::Unavailable(format!(
            "el adaptador simulado solo funciona con {GUARD_ENV}=1"
        )));
    }
    io.environment
        .var(BIN_ENV)
        .filter(|bin| Path::new(bin).is_absolute() && io.files.is_file(Path::new(bin)))
        .ok_or_else(|| {
            AdapterError::Unavailable(format!(
                "{BIN_ENV} debe ser la ruta absoluta del trabajador simulado"
            ))
        })
}

fn process_spec(request: &LaunchRequest, io: &ProviderIo) -> Result<ProcessSpec, AdapterError> {
    let executable = executable(io)?;
    let report = request
        .report
        .as_deref()
        .and_then(Path::to_str)
        .ok_or_else(|| {
            AdapterError::InvalidRequest("el adaptador simulado necesita --salida UTF-8".into())
        })?;
    let mut args = vec![
        "--modelo".to_string(),
        request.model.clone(),
        "--salida".into(),
        report.into(),
    ];
    if let Some(effort) = request
        .effort
        .as_deref()
        .filter(|effort| !effort.is_empty())
    {
        args.extend(["--esfuerzo".into(), effort.into()]);
    }
    Ok(ProcessSpec {
        executable,
        args,
        env: Vec::new(),
        stdin: StdinKind::Brief,
        brief_by_file: false,
        resources: Vec::new(),
    })
}

fn quota_file(path: &str, io: &ProviderIo) -> Result<QuotaSnapshot, AdapterError> {
    let bytes = io.files.read(Path::new(path), QUOTA_FILE_LIMIT)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| AdapterError::Protocol(format!("{QUOTA_ENV}: {error}")))
}

impl ProviderAdapter for Adapter {
    fn descriptor(&self) -> &'static ProviderDescriptor {
        &DESCRIPTOR
    }

    fn probe(
        &self,
        _integration: &Integration,
        _request: &ProbeRequest,
        io: &ProviderIo,
    ) -> Result<Availability, AdapterError> {
        Ok(Availability {
            ok: Some(executable(io).is_ok()),
            version: Some(Some(VERSION.into())),
            detail: None,
        })
    }

    fn command(
        &self,
        _integration: &Integration,
        request: &LaunchRequest,
        io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        process_spec(request, io).map(LaunchSpec::Process)
    }

    fn input(&self, launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError> {
        match launch {
            LaunchSpec::Process(_) => Ok(brief.as_bytes().to_vec()),
            LaunchSpec::Native(_) => Err(AdapterError::Unsupported),
        }
    }

    fn quota(
        &self,
        _integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        match io
            .environment
            .var(QUOTA_ENV)
            .filter(|path| !path.is_empty())
        {
            Some(path) => quota_file(&path, io).map(Some),
            None => Ok(Some(QuotaSnapshot {
                provider: DESCRIPTOR.id.into(),
                source: QUOTA_SOURCE.into(),
                observed_at: io
                    .environment
                    .now()
                    .to_rfc3339_opts(SecondsFormat::Secs, false),
                meters: Vec::new(),
                warnings: vec!["simulado sin telemetría".into()],
                extra_usage: None,
            })),
        }
    }

    fn transcript_sources(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        generic::Adapter.transcript_sources(run, io)
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        generic::Adapter.normalize(record, context)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{Adapter, BIN_ENV, GUARD_ENV, QUOTA_ENV};
    use crate::providers::contract::{self, FakeIo};
    use crate::providers::{
        AdapterError, LaunchRequest, LaunchSpec, NativeSpec, ProcessSpec, ProviderAdapter,
        QuotaSnapshot, TranscriptLocation, TranscriptSource,
    };

    const BRIEF: &str = "Encargo: ñandú\nSALIDA=0";

    crate::providers::contract::provider_contract!(Adapter);

    fn integration() -> orq_core::config::Integration {
        contract::integration_for(&Adapter.descriptor().integrations[0])
    }

    fn enabled(bin: &Path) -> FakeIo {
        FakeIo::default()
            .var(GUARD_ENV, "1")
            .var(BIN_ENV, bin.to_str().unwrap())
    }

    fn expected_spec(bin: &Path, request: &LaunchRequest, effort: Option<&str>) -> ProcessSpec {
        let mut args = vec![
            "--modelo".to_string(),
            "modelo-1".into(),
            "--salida".into(),
            request.report.as_ref().unwrap().display().to_string(),
        ];
        args.extend(
            effort
                .into_iter()
                .flat_map(|effort| ["--esfuerzo".into(), effort.into()]),
        );
        ProcessSpec {
            executable: bin.display().to_string(),
            args,
            ..contract::process_spec("")
        }
    }

    #[test]
    fn provider_contract_simulated_launches_the_fake_binary_with_the_brief() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-worker.exe");
        std::fs::write(&bin, b"").unwrap();
        let fake = enabled(&bin);
        for read_only in [false, true] {
            let request = contract::launch_request(read_only);
            contract::assert_process_launch(
                &Adapter,
                &integration(),
                &request,
                &fake,
                BRIEF,
                &expected_spec(&bin, &request, Some("high")),
                BRIEF.as_bytes(),
            );
        }
        let request = LaunchRequest {
            effort: None,
            ..contract::launch_request(false)
        };
        let spec = expected_spec(&bin, &request, None);
        assert_eq!(
            Adapter.command(&integration(), &request, &fake.io()),
            Ok(LaunchSpec::Process(spec))
        );
        assert!(fake.commands_run().is_empty());
    }

    #[test]
    fn provider_contract_simulated_requires_guard_absolute_binary_and_report() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-worker.exe");
        std::fs::write(&bin, b"").unwrap();
        let absent = dir.path().join("ausente.exe");
        let request = contract::launch_request(false);
        let launch = |fake: FakeIo| Adapter.command(&integration(), &request, &fake.io());
        assert_eq!(
            launch(FakeIo::default().var(BIN_ENV, bin.to_str().unwrap())),
            Err(AdapterError::Unavailable(
                "el adaptador simulado solo funciona con ORQUESTADOR_SIMULADO=1".into()
            ))
        );
        let missing_bin = Err(AdapterError::Unavailable(
            "ORQ_SIMULATED_BIN debe ser la ruta absoluta del trabajador simulado".into(),
        ));
        for bin in [
            None,
            Some("fake-worker.exe"),
            Some(dir.path().to_str().unwrap()),
            Some(absent.to_str().unwrap()),
        ] {
            let fake = FakeIo::default().var(GUARD_ENV, "1");
            let fake = match bin {
                Some(bin) => fake.var(BIN_ENV, bin),
                None => fake,
            };
            assert_eq!(launch(fake), missing_bin);
        }
        let without_report = LaunchRequest {
            report: None,
            ..contract::launch_request(false)
        };
        assert!(matches!(
            Adapter.command(&integration(), &without_report, &enabled(&bin).io()),
            Err(AdapterError::InvalidRequest(_))
        ));
        assert_eq!(
            Adapter.input(
                &LaunchSpec::Native(NativeSpec {
                    tool: "Agent".into(),
                    model: "modelo-1".into(),
                    effort: None,
                    note: String::new(),
                }),
                "brief"
            ),
            Err(AdapterError::Unsupported)
        );
    }

    #[test]
    fn provider_contract_simulated_probe_follows_the_guard() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-worker.exe");
        std::fs::write(&bin, b"").unwrap();
        for (fake, ok) in [
            (enabled(&bin), true),
            (FakeIo::default().var(BIN_ENV, bin.to_str().unwrap()), false),
            (FakeIo::default().var(GUARD_ENV, "1"), false),
        ] {
            contract::assert_probe(
                &Adapter,
                &integration(),
                &Default::default(),
                &fake,
                json!({"ok": ok, "version": "simulado"}),
            );
            assert!(fake.commands_run().is_empty());
        }
    }

    #[test]
    fn provider_contract_simulated_quota_is_manual_unless_a_file_is_given() {
        contract::assert_unknown_quota(&Adapter, &integration(), &FakeIo::default());
        contract::assert_quota(
            &Adapter,
            &integration(),
            &FakeIo::default().var(QUOTA_ENV, ""),
            Ok(Some(QuotaSnapshot {
                provider: "simulado".into(),
                source: "manual".into(),
                observed_at: "2026-12-02T18:00:00+00:00".into(),
                meters: Vec::new(),
                warnings: vec!["simulado sin telemetría".into()],
                extra_usage: None,
            })),
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("cuota.json");
        let reading = json!({"proveedor": "sim", "fuente": "manual", "hora": "2026-11-05T12:00:00+00:00",
                             "medidores": [{"id": "sim:5h", "scope": "sim", "restante_pct": 42, "bloqueado": false}],
                             "avisos": ["lectura simulada"]});
        std::fs::write(&file, reading.to_string()).unwrap();
        let fake = FakeIo::default().var(QUOTA_ENV, file.to_str().unwrap());
        contract::assert_quota(
            &Adapter,
            &integration(),
            &fake,
            Ok(Some(serde_json::from_value(reading).unwrap())),
        );
        std::fs::write(&file, "{\"proveedor\": \"sim\"").unwrap();
        assert!(matches!(
            Adapter.quota(&integration(), &fake.io()),
            Err(AdapterError::Protocol(_))
        ));
        assert!(matches!(
            Adapter.quota(
                &integration(),
                &FakeIo::default()
                    .var(QUOTA_ENV, dir.path().join("ausente.json").to_str().unwrap())
                    .io()
            ),
            Err(AdapterError::Unavailable(_))
        ));
    }

    #[test]
    fn provider_contract_simulated_reads_owned_logs_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let run = contract::observed_run(dir.path(), "simulado");
        contract::assert_transcript_sources(
            &Adapter,
            &run,
            &FakeIo::default(),
            &[
                TranscriptSource {
                    identity: "stdout".into(),
                    priority: 0,
                    location: TranscriptLocation::OwnedLog(run.stdout.clone()),
                },
                TranscriptSource {
                    identity: "stderr".into(),
                    priority: 1,
                    location: TranscriptLocation::OwnedLog(run.stderr.clone()),
                },
            ],
        );
        contract::assert_normalized(
            &Adapter,
            &contract::records("stderr", "diagnóstico: ñandú\n\n"),
            &[
                json!({"id": "stderr:0", "provider": "simulado", "kind": "message", "content": {"speaker": "system", "text": "diagnóstico: ñandú", "provisional": false}}),
            ],
        );
    }
}
