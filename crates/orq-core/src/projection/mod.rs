use serde::{Deserialize, Serialize};

pub fn task_agent_id(task_id: &str) -> String {
    format!("task:{task_id}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerRole {
    Orchestrator,
    Exploration,
    Implementation,
    Integration,
    Review,
}

impl WorkerRole {
    pub fn from_legacy(role: &str) -> Option<Self> {
        match role {
            "exploracion" => Some(Self::Exploration),
            "implementacion" => Some(Self::Implementation),
            "integracion" => Some(Self::Integration),
            "revision" => Some(Self::Review),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WorkerRole;

    #[test]
    fn maps_legacy_roles() {
        assert_eq!(
            WorkerRole::from_legacy("revision"),
            Some(WorkerRole::Review)
        );
        assert_eq!(WorkerRole::from_legacy("otro"), None);
    }
}
