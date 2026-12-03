use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::projection::WorkerRole;

pub const INPUT_SUMMARY_LIMIT: usize = 4 * 1024;
pub const TEXT_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub run_id: Uuid,
    pub agent_id: String,
    pub parent_agent_id: Option<String>,
    pub role: Option<WorkerRole>,
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub timestamp_source: TimestampSource,
    #[serde(flatten)]
    pub body: EventBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimestampSource {
    Provider,
    Received,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "content", rename_all = "snake_case")]
pub enum EventBody {
    Message(Message),
    ToolUse(ToolUse),
    ToolResult(ToolResult),
    ConsoleEnded(ConsoleEnded),
    Result(TurnResult),
    Status(Status),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub speaker: Speaker,
    pub text: String,
    pub provisional: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolUse {
    pub call_id: String,
    pub name: String,
    pub input_summary: String,
    #[serde(default)]
    pub console: Option<Console>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Console {
    pub command: String,
    pub description: Option<String>,
    pub background: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleEnded {
    pub call_id: String,
    pub outcome: ConsoleOutcome,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleOutcome {
    Succeeded,
    Failed,
    Canceled,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    pub call_id: String,
    pub output: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnResult {
    pub scope: ResultScope,
    pub outcome: ResultOutcome,
    pub summary: Option<String>,
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultScope {
    Turn,
    Worker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultOutcome {
    Succeeded,
    Failed,
    TimedOut,
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: StatusState,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusState {
    Starting,
    Running,
    Idle,
    AwaitingInput,
    Completed,
    Failed,
    TimedOut,
    Canceled,
    Interrupted,
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::{Event, EventBody};

    const TOOL_USE: &str = r#"{"id":"t","runId":"11111111-1111-4111-8111-111111111111","agentId":"task:1","parentAgentId":"root","role":null,"provider":"claude","model":null,"effort":null,"timestamp":"2026-12-02T18:00:00Z","receivedAt":"2026-12-02T18:00:01Z","timestampSource":"received","kind":"tool_use","content":{"callId":"tool_read","name":"Read","inputSummary":"README.md"}}"#;
    const TOOL_USE_BODY: &str = r#""kind":"tool_use","content":{"callId":"tool_read","name":"Read","inputSummary":"README.md"}"#;

    fn assert_round_trip(json: &str) {
        let event: Event = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_string(&event).unwrap(), json);
    }

    #[test]
    fn round_trips_the_contract_example() {
        assert_round_trip(
            r#"{"id":"message:1","runId":"11111111-1111-4111-8111-111111111111","agentId":"root","parentAgentId":null,"role":"orchestrator","provider":"claude","model":"haiku","effort":"low","timestamp":"2026-12-02T18:00:00Z","receivedAt":"2026-12-02T18:00:00Z","timestampSource":"provider","kind":"message","content":{"speaker":"assistant","text":"Inicio el trabajo.","provisional":false}}"#,
        );
    }

    #[test]
    fn round_trips_every_body_kind() {
        for body in [
            r#""kind":"tool_use","content":{"callId":"tool_read","name":"Read","inputSummary":"README.md","console":null}"#,
            r#""kind":"tool_use","content":{"callId":"call_1","name":"Bash","inputSummary":"ls","console":{"command":"ls","description":null,"background":true}}"#,
            r#""kind":"tool_result","content":{"callId":"call_1","output":"Hecho","isError":false}"#,
            r#""kind":"console_ended","content":{"callId":"call_1","outcome":"unknown","exitCode":null,"durationMs":300}"#,
            r#""kind":"result","content":{"scope":"turn","outcome":"timed_out","summary":null,"exitCode":null}"#,
            r#""kind":"status","content":{"state":"awaiting_input","detail":null}"#,
        ] {
            assert_round_trip(&TOOL_USE.replace(TOOL_USE_BODY, body));
        }
    }

    #[test]
    fn reads_legacy_tool_use_without_console() {
        let event: Event = serde_json::from_str(TOOL_USE).unwrap();
        let EventBody::ToolUse(tool) = &event.body else {
            panic!("tool_use expected");
        };
        assert_eq!(tool.console, None);
        let json = serde_json::to_value(event).unwrap();
        assert_eq!(
            json["content"].get("console"),
            Some(&serde_json::Value::Null)
        );
    }
}
