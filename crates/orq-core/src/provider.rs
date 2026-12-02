use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationKind {
    Nativo,
    Cli,
    Simulado,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderFeature {
    Catalog,
    SessionMetadata,
    ResultClassification,
    FinalReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntegrationDescriptor {
    pub id: &'static str,
    pub kind: IntegrationKind,
    pub verified: bool,
    pub executables: &'static [&'static str],
    pub features: &'static [ProviderFeature],
    pub quota_source: Option<&'static str>,
    pub brief_by_file: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProviderDescriptor {
    pub id: &'static str,
    pub name: &'static str,
    pub color: &'static str,
    pub icon: &'static str,
    #[serde(skip)]
    pub integrations: &'static [IntegrationDescriptor],
}

#[cfg(test)]
mod tests {
    use super::{IntegrationDescriptor, IntegrationKind, ProviderDescriptor};

    static EXAMPLE: ProviderDescriptor = ProviderDescriptor {
        id: "example",
        name: "Example",
        color: "#3B6C75",
        icon: "◇",
        integrations: &[IntegrationDescriptor {
            id: "example-cli",
            kind: IntegrationKind::Cli,
            verified: true,
            executables: &["example"],
            features: &[],
            quota_source: None,
            brief_by_file: false,
        }],
    };

    #[test]
    fn projects_descriptor_for_the_ui() {
        assert_eq!(
            serde_json::to_string(&EXAMPLE).unwrap(),
            r##"{"id":"example","name":"Example","color":"#3B6C75","icon":"◇"}"##
        );
    }
}
