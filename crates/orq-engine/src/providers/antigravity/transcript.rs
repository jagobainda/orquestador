use std::path::{Path, PathBuf};

use orq_core::event::{
    EventBody, INPUT_SUMMARY_LIMIT, Message, ResultOutcome, ResultScope, Speaker, Status,
    StatusState, TEXT_LIMIT, ToolResult, ToolUse, TurnResult,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::truthy;
use crate::providers::{
    AdapterError, ObservedEvent, ObservedRun, ProviderIo, RecordPayload, SessionMetadata,
    TranscriptContext, TranscriptLocation, TranscriptRecord, TranscriptSource, bounded_text,
};

const STDOUT_LIMIT: u64 = 64 << 20;
const CORRELATION_LIMIT: usize = 4096;
const UNREDACTED_TEXT_LIMIT: usize = 2 * TEXT_LIMIT;
const CONVERSATIONS_DIR: [&str; 3] = [".gemini", "antigravity-cli", "conversations"];
const TOKEN_KEYS: [(&str, &str); 5] = [
    ("entrada", "input_tokens"),
    ("salida", "output_tokens"),
    ("pensamiento", "thinking_tokens"),
    ("cache_leida", "cache_read_tokens"),
    ("total", "total_tokens"),
];

pub(super) fn json_lines(bytes: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn stdout_entries(run: &ObservedRun, io: &ProviderIo) -> Result<Vec<Value>, AdapterError> {
    Ok(json_lines(&io.files.read(&run.stdout, STDOUT_LIMIT)?))
}

fn copy_truthy(fields: &mut Map<String, Value>, key: &str, value: &Value) {
    if truthy(value) {
        fields.insert(key.into(), value.clone());
    }
}

fn result_metadata(fields: &mut Map<String, Value>, entry: &Value) {
    let result = &entry["result"];
    copy_truthy(fields, "sesion", &result["conversation_id"]);
    copy_truthy(fields, "estado_resultado", &result["status"]);
    copy_truthy(fields, "error", &result["error"]);
    if !result["num_turns"].is_null() {
        fields.insert("turnos".into(), result["num_turns"].clone());
    }
    let denied = [&result["denied_actions"], &entry["denied_actions"]]
        .into_iter()
        .find(|denied| truthy(denied));
    if let Some(denied) = denied {
        fields.insert("acciones_denegadas".into(), denied.clone());
    }
    if let Some(usage) = result["usage"].as_object() {
        let tokens: Map<String, Value> = TOKEN_KEYS
            .iter()
            .map(|(key, field)| {
                (
                    (*key).into(),
                    usage.get(*field).cloned().unwrap_or(json!(0)),
                )
            })
            .collect();
        fields.insert("tokens".into(), tokens.into());
        fields.insert(
            "nota_tokens".into(),
            json!("tokens de ejecución, no porcentaje de cuota"),
        );
    }
}

pub(super) fn session_metadata(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<SessionMetadata>, AdapterError> {
    let mut fields = Map::new();
    for entry in stdout_entries(run, io)? {
        match entry["event"].as_str() {
            Some("init") => {
                let init = &entry["init"];
                copy_truthy(&mut fields, "sesion", &entry["conversation_id"]);
                copy_truthy(&mut fields, "modelo", &init["model"]);
                copy_truthy(&mut fields, "modo_permisos", &init["permission_mode"]);
                copy_truthy(&mut fields, "agente", &init["agent"]);
            }
            Some("result") => result_metadata(&mut fields, &entry),
            _ => {}
        }
    }
    Ok((!fields.is_empty()).then_some(SessionMetadata(fields)))
}

pub(super) fn final_report(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<String>, AdapterError> {
    Ok(stdout_entries(run, io)?
        .iter()
        .filter(|entry| entry["event"] == "result")
        .filter_map(|entry| entry["result"]["response"].as_str())
        .rfind(|response| !response.trim().is_empty())
        .map(str::to_owned))
}

pub(super) fn sources(run: &ObservedRun) -> Vec<TranscriptSource> {
    vec![TranscriptSource {
        identity: "stdout".into(),
        priority: 0,
        location: TranscriptLocation::OwnedLog(run.stdout.clone()),
    }]
}

pub fn conversation_source(run: &ObservedRun, io: &ProviderIo) -> Option<TranscriptSource> {
    let conversation = Uuid::parse_str(run.session_id.as_deref()?).ok()?;
    let path = io
        .environment
        .home()
        .filter(|home| home.is_absolute())?
        .join(CONVERSATIONS_DIR.iter().collect::<PathBuf>())
        .join(format!("{conversation}.db"));
    records_conversation(&path, conversation).then(|| TranscriptSource {
        identity: "conversation".into(),
        priority: 1,
        location: TranscriptLocation::VendorLookup(path),
    })
}

fn immutable_read_only_uri(path: &Path) -> Option<String> {
    let path = path
        .to_str()?
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    let root = if path.starts_with('/') { "" } else { "/" };
    Some(format!("file:{root}{path}?mode=ro&immutable=1"))
}

fn records_conversation(path: &Path, conversation: Uuid) -> bool {
    let Some(uri) = immutable_read_only_uri(path) else {
        return false;
    };
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(uri, flags)
        .and_then(|database| {
            database.query_row(
                "SELECT count(*) FROM trajectory_meta WHERE cascade_id = ?1",
                [conversation.to_string()],
                |row| row.get::<_, i64>(0),
            )
        })
        .is_ok_and(|matches| matches == 1)
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn summary(input: &Value) -> String {
    let only = input
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.values().next());
    match only.unwrap_or(input) {
        Value::String(text) => text.clone(),
        _ => text(input),
    }
}

fn message(text: &str, provisional: bool) -> Option<EventBody> {
    (!text.trim().is_empty()).then(|| {
        EventBody::Message(Message {
            speaker: Speaker::Assistant,
            text: bounded_text(text, TEXT_LIMIT),
            provisional,
        })
    })
}

fn tool_events(step: &Value, call_id: &str, done: bool) -> Vec<(String, EventBody)> {
    let info = &step["tool_info"];
    let name = info["name"].as_str().or(step["tool_name"].as_str());
    let mut events = Vec::new();
    if done || !info["parameters"].is_null() {
        events.push((
            format!("tool:{call_id}"),
            EventBody::ToolUse(ToolUse {
                call_id: bounded_text(call_id, TEXT_LIMIT),
                name: bounded_text(name.unwrap_or_default(), TEXT_LIMIT),
                input_summary: bounded_text(&summary(&info["parameters"]), INPUT_SUMMARY_LIMIT),
            }),
        ));
    }
    if done {
        let error = &info["error"];
        let failed = truthy(error);
        let output = if failed {
            error["message"]
                .as_str()
                .map_or_else(|| text(error), str::to_owned)
        } else {
            text(&info["output"])
        };
        events.push((
            format!("tool:{call_id}:result"),
            EventBody::ToolResult(ToolResult {
                call_id: bounded_text(call_id, TEXT_LIMIT),
                output: bounded_text(&output, TEXT_LIMIT),
                is_error: failed,
            }),
        ));
    }
    events
}

fn step_text(
    step: &Value,
    id: String,
    done: bool,
    key: String,
    context: &mut TranscriptContext,
) -> Option<(String, String, EventBody)> {
    let delta = step["text_delta"].as_str();
    if delta.is_none() && !done {
        return None;
    }
    let mut text = context.correlation.remove(&id).unwrap_or_default();
    text.push_str(delta.unwrap_or_default());
    text.truncate(text.floor_char_boundary(UNREDACTED_TEXT_LIMIT));
    let body = message(&text, !done);
    if !done && context.correlation.len() < CORRELATION_LIMIT {
        context.correlation.insert(id.clone(), text);
    }
    body.map(|body| (key, id, body))
}

fn step_update(
    step: &Value,
    key: String,
    context: &mut TranscriptContext,
) -> Vec<(String, String, EventBody)> {
    let Some(index) = step["step_index"].as_u64() else {
        return Vec::new();
    };
    let call_id = format!(
        "{}:{index}",
        step["conversation_id"].as_str().unwrap_or_default()
    );
    let done = step["state"] == "DONE";
    if step["step_type"] == "tool" {
        return tool_events(step, &call_id, done)
            .into_iter()
            .map(|(id, body)| (id.clone(), id, body))
            .collect();
    }
    step_text(step, format!("step:{call_id}"), done, key, context)
        .into_iter()
        .collect()
}

fn turn_result(result: &Value) -> Option<EventBody> {
    let outcome = match result["status"].as_str()? {
        "SUCCESS" => ResultOutcome::Succeeded,
        "CANCELED" | "INTERRUPTED" => ResultOutcome::Canceled,
        "ERROR" | "INVALID" => ResultOutcome::Failed,
        "WAITING" => return Some(status(StatusState::AwaitingInput)),
        "RUNNING" => return Some(status(StatusState::Running)),
        _ => return None,
    };
    Some(EventBody::Result(TurnResult {
        scope: ResultScope::Turn,
        outcome,
        summary: result["response"]
            .as_str()
            .filter(|response| !response.trim().is_empty())
            .map(|response| bounded_text(response, TEXT_LIMIT)),
        exit_code: None,
    }))
}

fn status(state: StatusState) -> EventBody {
    EventBody::Status(Status {
        state,
        detail: None,
    })
}

pub(super) fn normalize(
    record: &TranscriptRecord,
    context: &mut TranscriptContext,
) -> Vec<ObservedEvent> {
    let RecordPayload::Json(entry) = &record.payload else {
        return Vec::new();
    };
    let key = format!("{}:{}", record.source, record.offset);
    let events = match entry["event"].as_str() {
        Some("init") => vec![(key.clone(), key, status(StatusState::Running))],
        Some("step_update") => step_update(&entry["step_update"], key, context),
        Some("result") => turn_result(&entry["result"])
            .map(|body| (key.clone(), key, body))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    events
        .into_iter()
        .map(|(dedup_key, id, body)| ObservedEvent {
            dedup_key,
            event: context.event(id, None, body),
        })
        .collect()
}
