pub mod transcript;

use orq_core::config::Integration;
use orq_core::provider::{IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature};

use super::{
    AdapterError, Availability, LaunchRequest, LaunchSpec, ObservedEvent, ProbeRequest, ProviderAdapter, ProviderIo,
    TranscriptContext, TranscriptRecord,
};

pub struct Adapter;

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "codex",
    name: "Codex",
    color: "#2E6F8E",
    icon: "◎",
    integrations: &[
        IntegrationDescriptor {
            id: "codex-cli",
            kind: IntegrationKind::Cli,
            verified: true,
            executables: &["codex"],
            features: &[ProviderFeature::Catalog],
            quota_source: Some("codex-app-server"),
            brief_by_file: false,
        },
    ],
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
        Err(AdapterError::NotImplemented)
    }

    fn command(
        &self,
        _integration: &Integration,
        _request: &LaunchRequest,
        _io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        Err(AdapterError::NotImplemented)
    }

    fn input(&self, _launch: &LaunchSpec, _brief: &str) -> Result<Vec<u8>, AdapterError> {
        Err(AdapterError::NotImplemented)
    }

    fn normalize(
        &self,
        _record: &TranscriptRecord,
        _context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        Err(AdapterError::NotImplemented)
    }
}
