use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use orq_core::config::ValidationRegistry;
use orq_core::provider::{IntegrationKind, ProviderDescriptor};
use regex::Regex;

use super::{METER_DIAGNOSTIC, ProviderAdapter, generic};

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{1,31}$").unwrap());
static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9A-Fa-f]{6}$").unwrap());

#[derive(Clone, Copy)]
pub struct Registry<'a> {
    adapters: &'a [&'a dyn ProviderAdapter],
}

impl<'a> Registry<'a> {
    pub const fn new(adapters: &'a [&'a dyn ProviderAdapter]) -> Self {
        Self { adapters }
    }

    pub fn adapters(&self) -> &'a [&'a dyn ProviderAdapter] {
        self.adapters
    }

    pub fn descriptors(&self) -> impl Iterator<Item = &'static ProviderDescriptor> + 'a {
        self.adapters.iter().map(|adapter| adapter.descriptor())
    }

    pub fn find(&self, integration_id: &str) -> Option<&'a dyn ProviderAdapter> {
        self.adapters.iter().copied().find(|adapter| {
            adapter
                .descriptor()
                .integrations
                .iter()
                .any(|integration| integration.id == integration_id)
        })
    }

    pub fn find_or_generic(&self, integration_id: &str) -> &'a dyn ProviderAdapter {
        self.find(integration_id).unwrap_or(&generic::Adapter)
    }

    pub(crate) fn find_quota_source(&self, source: &str) -> Option<&'a dyn ProviderAdapter> {
        self.adapters.iter().copied().find(|adapter| {
            adapter
                .descriptor()
                .integrations
                .iter()
                .any(|integration| integration.quota_source == Some(source))
        })
    }

    pub fn provider_for<'i>(
        &self,
        integration_ids: impl IntoIterator<Item = &'i str>,
    ) -> Option<&'static ProviderDescriptor> {
        integration_ids
            .into_iter()
            .find_map(|id| self.find(id))
            .map(|adapter| adapter.descriptor())
    }

    pub fn validation(&self) -> ValidationRegistry<'static> {
        ValidationRegistry::new(
            self.descriptors(),
            self.descriptors()
                .flat_map(|descriptor| descriptor.integrations)
                .filter_map(|integration| integration.quota_source),
            METER_DIAGNOSTIC,
        )
    }

    pub fn validate(&self) -> Result<(), RegistryError> {
        let mut providers = HashSet::new();
        let mut integrations = HashSet::new();
        let mut quota_sources = HashMap::new();
        for descriptor in self.descriptors() {
            validate_presentation(descriptor)?;
            if !providers.insert(descriptor.id) {
                return Err(RegistryError(format!(
                    "proveedor '{}' duplicado",
                    descriptor.id
                )));
            }
            for integration in descriptor.integrations {
                if !ID.is_match(integration.id) {
                    return Err(RegistryError(format!(
                        "integración '{}': id no válido",
                        integration.id
                    )));
                }
                if !integrations.insert(integration.id) {
                    return Err(RegistryError(format!(
                        "integración '{}' duplicada",
                        integration.id
                    )));
                }
                if (integration.kind == IntegrationKind::Nativo)
                    != integration.executables.is_empty()
                {
                    return Err(RegistryError(format!(
                        "integración '{}': los ejecutables no corresponden a su tipo",
                        integration.id
                    )));
                }
                if let Some(source) = integration.quota_source {
                    let owner = quota_sources.entry(source).or_insert(descriptor.id);
                    if !ID.is_match(source) || *owner != descriptor.id {
                        return Err(RegistryError(format!(
                            "fuente de cuota '{source}' no válida o compartida entre proveedores"
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}

fn validate_presentation(descriptor: &ProviderDescriptor) -> Result<(), RegistryError> {
    let invalid = |field: &str| {
        Err(RegistryError(format!(
            "proveedor '{}': {field} no válido",
            descriptor.id
        )))
    };
    let icon_chars = descriptor.icon.chars().count();
    if !ID.is_match(descriptor.id) {
        invalid("id")
    } else if descriptor.name.trim().is_empty() {
        invalid("nombre")
    } else if !COLOR.is_match(descriptor.color) {
        invalid("color")
    } else if !(1..=2).contains(&icon_chars)
        || descriptor.icon.chars().any(|character| {
            character.is_control() || character.is_whitespace() || "<>&\"'".contains(character)
        })
    {
        invalid("icono")
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RegistryError(pub String);

#[cfg(test)]
mod tests {
    use orq_core::config::Integration;
    use orq_core::provider::IntegrationDescriptor;

    use super::*;
    use crate::providers::{
        AdapterError, Availability, LaunchRequest, LaunchSpec, ObservedEvent, ProbeRequest,
        ProviderIo, TranscriptContext, TranscriptRecord,
    };

    struct Described(&'static ProviderDescriptor);

    impl ProviderAdapter for Described {
        fn descriptor(&self) -> &'static ProviderDescriptor {
            self.0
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

        fn normalize(
            &self,
            _record: &TranscriptRecord,
            _context: &mut TranscriptContext,
        ) -> Result<Vec<ObservedEvent>, AdapterError> {
            Ok(Vec::new())
        }
    }

    const CLI: IntegrationDescriptor = IntegrationDescriptor {
        id: "prueba-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["prueba"],
        features: &[],
        quota_source: Some("prueba-uso"),
        brief_by_file: false,
    };

    const VALID: ProviderDescriptor = ProviderDescriptor {
        id: "prueba",
        name: "Prueba",
        color: "#3B6C75",
        icon: "◇",
        integrations: &[CLI],
    };

    fn validate(descriptors: &[&'static ProviderDescriptor]) -> Result<(), RegistryError> {
        let adapters: Vec<Described> = descriptors.iter().copied().map(Described).collect();
        let adapters: Vec<&dyn ProviderAdapter> = adapters
            .iter()
            .map(|adapter| adapter as &dyn ProviderAdapter)
            .collect();
        Registry::new(&adapters).validate()
    }

    #[test]
    fn provider_contract_registry_rejects_invalid_descriptors() {
        static LOGO: ProviderDescriptor = ProviderDescriptor {
            icon: "<svg>",
            ..VALID
        };
        static COLOR: ProviderDescriptor = ProviderDescriptor {
            id: "color",
            color: "red",
            integrations: &[],
            ..VALID
        };
        static NATIVE_EXECUTABLE: ProviderDescriptor = ProviderDescriptor {
            integrations: &[IntegrationDescriptor {
                kind: IntegrationKind::Nativo,
                ..CLI
            }],
            ..VALID
        };
        static OTHER: ProviderDescriptor = ProviderDescriptor {
            id: "otro",
            integrations: &[IntegrationDescriptor {
                id: "otro-cli",
                ..CLI
            }],
            ..VALID
        };
        static SAME_INTEGRATION: ProviderDescriptor = ProviderDescriptor {
            id: "otro",
            integrations: &[IntegrationDescriptor {
                quota_source: None,
                ..CLI
            }],
            ..VALID
        };
        assert_eq!(validate(&[&VALID]), Ok(()));
        for (descriptors, error) in [
            (&[&LOGO][..], "proveedor 'prueba': icono no válido"),
            (&[&COLOR], "proveedor 'color': color no válido"),
            (
                &[&NATIVE_EXECUTABLE],
                "integración 'prueba-cli': los ejecutables no corresponden a su tipo",
            ),
            (&[&VALID, &VALID], "proveedor 'prueba' duplicado"),
            (
                &[&VALID, &SAME_INTEGRATION],
                "integración 'prueba-cli' duplicada",
            ),
            (
                &[&VALID, &OTHER],
                "fuente de cuota 'prueba-uso' no válida o compartida entre proveedores",
            ),
        ] {
            assert_eq!(validate(descriptors), Err(RegistryError(error.into())));
        }
    }
}
