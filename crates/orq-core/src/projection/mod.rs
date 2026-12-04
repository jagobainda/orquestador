use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::event::Event;
use crate::interaction::{Interaction, InteractionRef};

pub const ROOT_AGENT_ID: &str = "root";
pub const LAUNCH_AGENT_PREFIX: &str = "launch:";

pub fn task_agent_id(task_id: &str) -> String {
    format!("task:{task_id}")
}

pub fn launch_agent_id(launch_id: Uuid) -> String {
    format!("{LAUNCH_AGENT_PREFIX}{launch_id}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: Uuid,
    pub path: String,
    pub last_opened_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: Uuid,
    pub project_id: Uuid,
    pub state: RunState,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub host_session_id: Option<String>,
    pub resume_command: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Starting,
    Running,
    Idle,
    AwaitingInput,
    Paused,
    Stopping,
    Completed,
    Failed,
    Canceled,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worker {
    pub id: String,
    pub parent_id: Option<String>,
    pub phase: Option<String>,
    pub role: Option<WorkerRole>,
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub selection_reason: Option<String>,
    pub state: WorkerState,
    pub started_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i64>,
    pub assigned_files: Vec<String>,
    pub report: Option<String>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Starting,
    Running,
    Completed,
    Failed,
    TimedOut,
    Canceled,
    Unknown,
}

impl WorkerState {
    pub fn from_legacy(state: &str) -> Self {
        match state {
            "en_curso" | "lanzado" => Self::Running,
            "terminado" => Self::Completed,
            "fallido" => Self::Failed,
            "timeout" => Self::TimedOut,
            "cancelado" => Self::Canceled,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunEventFrame {
    pub seq: u64,
    #[serde(flatten)]
    pub payload: FramePayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum FramePayload {
    #[serde(rename = "worker.upserted")]
    WorkerUpserted(Worker),
    #[serde(rename = "transcript.upserted")]
    TranscriptUpserted(Event),
    #[serde(rename = "run.updated")]
    RunUpdated(Run),
    #[serde(rename = "interaction.opened")]
    InteractionOpened(OpenedInteraction),
    #[serde(rename = "interaction.closed")]
    InteractionClosed(ClosedInteraction),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OpenedInteraction {
    Full(Interaction),
    Ref(InteractionRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedInteraction {
    pub id: Uuid,
    pub outcome: InteractionOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionOutcome {
    Answered,
    Withdrawn,
    Expired,
}

#[cfg(test)]
mod tests {
    use super::{
        FramePayload, OpenedInteraction, RunEventFrame, RunState, WorkerRole, WorkerState,
    };

    fn assert_round_trip(json: &str) -> RunEventFrame {
        let frame: RunEventFrame = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_string(&frame).unwrap(), json);
        frame
    }

    #[test]
    fn round_trips_the_contract_worker_frame() {
        let frame = assert_round_trip(
            r#"{"seq":18,"type":"worker.upserted","data":{"id":"launch:33333333-3333-4333-8333-333333333333","parentId":"root","phase":"pistas","role":"implementation","provider":"example","model":"model-1","effort":"high","selectionReason":"Calidad demostrada","state":"running","startedAt":"2026-12-02T18:00:00Z","durationMs":null,"exitCode":null,"assignedFiles":["src/example.rs"],"report":null}}"#,
        );
        assert!(matches!(frame.payload, FramePayload::WorkerUpserted(_)));
    }

    #[test]
    fn round_trips_run_and_interaction_frames() {
        assert_round_trip(
            r#"{"seq":1,"type":"run.updated","data":{"id":"11111111-1111-4111-8111-111111111111","projectId":"44444444-4444-4444-8444-444444444444","state":"awaiting_input","startedAt":"2026-12-02T18:00:00Z","endedAt":null,"hostSessionId":null,"resumeCommand":null}}"#,
        );
        let opened = assert_round_trip(
            r#"{"seq":2,"type":"interaction.opened","data":{"id":"22222222-2222-4222-8222-222222222222","kind":"permission"}}"#,
        );
        assert!(matches!(
            opened.payload,
            FramePayload::InteractionOpened(OpenedInteraction::Ref(_))
        ));
        let full = assert_round_trip(
            r#"{"seq":3,"type":"interaction.opened","data":{"kind":"permission","id":"22222222-2222-4222-8222-222222222222","sourceAgentId":null,"createdAt":"2026-12-02T18:00:00Z","tool":"Bash","inputSummary":"npm test","rememberRules":[]}}"#,
        );
        assert!(matches!(
            full.payload,
            FramePayload::InteractionOpened(OpenedInteraction::Full(_))
        ));
        assert_round_trip(
            r#"{"seq":4,"type":"interaction.closed","data":{"id":"22222222-2222-4222-8222-222222222222","outcome":"withdrawn"}}"#,
        );
        assert_eq!(
            serde_json::to_string(&RunState::Paused).unwrap(),
            r#""paused""#
        );
    }

    #[test]
    fn maps_legacy_roles_and_states() {
        assert_eq!(
            WorkerRole::from_legacy("revision"),
            Some(WorkerRole::Review)
        );
        assert_eq!(WorkerRole::from_legacy("otro"), None);
        assert_eq!(WorkerState::from_legacy("lanzado"), WorkerState::Running);
        assert_eq!(WorkerState::from_legacy("en_curso"), WorkerState::Running);
        assert_eq!(WorkerState::from_legacy("timeout"), WorkerState::TimedOut);
        assert_eq!(WorkerState::from_legacy("cancelado"), WorkerState::Canceled);
        assert_eq!(WorkerState::from_legacy("raro"), WorkerState::Unknown);
    }
}
