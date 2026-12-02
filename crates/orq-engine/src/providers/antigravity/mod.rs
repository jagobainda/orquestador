pub mod transcript;

use orq_core::config::Integration;
use orq_core::provider::{IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature};

use super::{
    AdapterError, Availability, LaunchRequest, LaunchSpec, ObservedEvent, ProbeRequest, ProviderAdapter, ProviderIo,
    TranscriptContext, TranscriptRecord,
};

pub struct Adapter;

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "antigravity",
    name: "Antigravity",
    color: "#2F7D4F",
    icon: "△",
    integrations: &[
        IntegrationDescriptor {
            id: "antigravity-cli",
            kind: IntegrationKind::Cli,
            verified: true,
            executables: &["agy"],
            features: &[ProviderFeature::Catalog, ProviderFeature::SessionMetadata, ProviderFeature::ResultClassification, ProviderFeature::FinalReport],
            quota_source: Some("antigravity-usage"),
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
