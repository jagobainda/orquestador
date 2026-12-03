use std::borrow::Cow;

use orq_core::config::Integration;
use orq_core::event::{EventBody, Message, Speaker, TEXT_LIMIT};
use orq_core::provider::ProviderDescriptor;
use orq_core::secrets::bounded_text;

use super::{
    AdapterError, Availability, LaunchRequest, LaunchSpec, ObservedEvent, ObservedRun,
    ProbeRequest, ProviderAdapter, ProviderIo, RecordPayload, TranscriptContext,
    TranscriptLocation, TranscriptRecord, TranscriptSource,
};

pub struct Adapter;

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "generico",
    name: "Genérico",
    color: "#524D43",
    icon: "○",
    integrations: &[],
};

impl ProviderAdapter for Adapter {
    fn descriptor(&self) -> &'static ProviderDescriptor {
        &DESCRIPTOR
    }

    fn probe(
        &self,
        _integration: &Integration,
        _request: &ProbeRequest,
        _io: &ProviderIo,
    ) -> Result<Availability, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn command(
        &self,
        _integration: &Integration,
        _request: &LaunchRequest,
        _io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn input(&self, _launch: &LaunchSpec, _brief: &str) -> Result<Vec<u8>, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn transcript_sources(
        &self,
        run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        Ok(vec![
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
        ])
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        let text = match &record.payload {
            RecordPayload::Text(text) => Cow::Borrowed(text.as_str()),
            RecordPayload::Json(value) => Cow::Owned(value.to_string()),
        };
        let text = text.trim_end();
        if text.trim_start().is_empty() {
            return Ok(Vec::new());
        }
        let id = format!("{}:{}", record.source, record.offset);
        let body = EventBody::Message(Message {
            speaker: Speaker::System,
            text: bounded_text(text, TEXT_LIMIT),
            provisional: false,
        });
        Ok(vec![ObservedEvent {
            event: context.event(id.clone(), None, body),
            dedup_key: id,
        }])
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Adapter;
    use crate::providers::contract::{self, FakeIo};
    use crate::providers::{
        AdapterError, LaunchSpec, ProbeRequest, ProviderAdapter, REGISTRY, Registry,
        TranscriptLocation, TranscriptSource,
    };

    #[test]
    fn provider_contract_generic_serves_unknown_integrations() {
        Registry::new(&[&Adapter]).validate().unwrap();
        let adapter = REGISTRY.find_or_generic("integracion-retirada");
        assert_eq!(adapter.descriptor().id, "generico");
        assert_eq!(
            serde_json::to_value(adapter.descriptor()).unwrap(),
            json!({"id": "generico", "name": "Genérico", "color": "#524D43", "icon": "○"})
        );
        assert_eq!(
            REGISTRY.find_or_generic("codex-cli").descriptor().id,
            "codex"
        );
    }

    #[test]
    fn provider_contract_generic_exposes_no_launch_or_probe() {
        let fake = FakeIo::default();
        let io = fake.io();
        let integration = contract::integration_config("retirada-cli", "retirada");
        assert_eq!(
            Adapter.probe(&integration, &ProbeRequest::default(), &io),
            Err(AdapterError::Unsupported)
        );
        assert_eq!(
            Adapter.command(&integration, &contract::launch_request(false), &io),
            Err(AdapterError::Unsupported)
        );
        assert_eq!(
            Adapter.input(
                &LaunchSpec::Process(contract::process_spec("retirada")),
                "brief"
            ),
            Err(AdapterError::Unsupported)
        );
        assert_eq!(Adapter.catalog(&integration, &io), Ok(None));
        assert_eq!(Adapter.quota(&integration, &io), Ok(None));
        assert!(fake.commands_run().is_empty());
    }

    #[test]
    fn provider_contract_generic_reads_owned_logs_as_bounded_text() {
        let dir = tempfile::tempdir().unwrap();
        let run = contract::observed_run(dir.path(), "integracion-retirada");
        let fake = FakeIo::default();
        contract::assert_transcript_sources(
            &Adapter,
            &run,
            &fake,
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
        let long = "é".repeat(40_000);
        contract::assert_normalized(
            &Adapter,
            &contract::records(
                "stdout",
                &format!("Salida del trabajador\r\n\n{{\"tipo\":1}}\n{long}\n"),
            ),
            &[
                json!({"id": "stdout:0", "agentId": "launch:33333333-3333-4333-8333-333333333333", "timestampSource": "received", "kind": "message", "content": {"speaker": "system", "text": "Salida del trabajador", "provisional": false}}),
                json!({"id": "stdout:24", "content": {"speaker": "system", "text": "{\"tipo\":1}", "provisional": false}}),
                json!({"id": "stdout:35", "content": {"speaker": "system", "text": "é".repeat(32_768), "provisional": false}}),
            ],
        );
    }

    #[test]
    fn provider_contract_generic_never_fails_the_view() {
        contract::assert_tolerates_malformed(&Adapter);
    }
}
