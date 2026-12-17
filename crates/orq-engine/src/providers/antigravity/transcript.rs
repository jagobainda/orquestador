use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use orq_core::event::{
    EventBody, INPUT_SUMMARY_LIMIT, Message, ResultOutcome, ResultScope, Speaker, Status,
    StatusState, TEXT_LIMIT, ToolResult, ToolUse, TurnResult,
};
use orq_core::secrets::{bounded_text, redact_secrets};
use orq_core::text::{has_content, non_empty_str};
use regex::Regex;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::providers::{
    AdapterError, ObservedEvent, ObservedRun, ProviderIo, RecordPayload, SessionMetadata,
    TranscriptContext, TranscriptLocation, TranscriptRecord, TranscriptSource, json_lines,
    last_stderr_line,
};

const STDOUT_LIMIT: u64 = 64 << 20;
const STDERR_ERROR: &str = "AGY_ERROR:";
const HEADLESS_DENIAL: &str = "permiso denegado en modo headless: ";
const SUCCESS: &str = "SUCCESS";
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

static DENIED_PERMISSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(permission (?:was )?denied|denied permission|permission\b.*\bauto-denied)\b",
    )
    .unwrap()
});

fn stdout_entries(run: &ObservedRun, io: &ProviderIo) -> Result<Vec<Value>, AdapterError> {
    Ok(json_lines(&String::from_utf8_lossy(
        &io.files.read(&run.stdout, STDOUT_LIMIT)?,
    ))
    .collect())
}

fn copy_text(fields: &mut Map<String, Value>, key: &str, value: &Value) {
    if let Some(text) = non_empty_str(value) {
        fields.insert(key.into(), text.into());
    }
}

fn result_metadata(fields: &mut Map<String, Value>, entry: &Value) {
    let result = &entry["result"];
    copy_text(fields, "sesion", &result["conversation_id"]);
    copy_text(fields, "estado_resultado", &result["status"]);
    if has_content(&result["error"]) {
        fields.insert("error".into(), result["error"].clone());
    }
    if !result["num_turns"].is_null() {
        fields.insert("turnos".into(), result["num_turns"].clone());
    }
    let denied = [&result["denied_actions"], &entry["denied_actions"]]
        .into_iter()
        .find(|denied| denied.as_array().is_some_and(|denied| !denied.is_empty()));
    if let Some(denied) = denied {
        fields.insert("acciones_denegadas".into(), denied.clone());
    }
    if let Some(usage) = result["usage"].as_object() {
        let tokens: Map<String, Value> = TOKEN_KEYS
            .iter()
            .filter_map(|(key, field)| {
                let count = usage.get(*field).filter(|count| count.is_u64())?;
                Some(((*key).into(), count.clone()))
            })
            .collect();
        if !tokens.is_empty() {
            fields.insert("tokens".into(), tokens.into());
            fields.insert(
                "nota_tokens".into(),
                json!("tokens de ejecución, no porcentaje de cuota"),
            );
        }
    }
}

pub(super) fn session_metadata(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<SessionMetadata>, AdapterError> {
    let mut fields = Map::new();
    let entries = stdout_entries(run, io)?;
    for entry in &entries {
        match entry["event"].as_str() {
            Some("init") => {
                let init = &entry["init"];
                copy_text(&mut fields, "sesion", &entry["conversation_id"]);
                copy_text(&mut fields, "modelo", &init["model"]);
                copy_text(&mut fields, "modo_permisos", &init["permission_mode"]);
                copy_text(&mut fields, "agente", &init["agent"]);
            }
            Some("result") => result_metadata(&mut fields, entry),
            _ => {}
        }
    }
    if !fields.contains_key("error")
        && fields.get("estado_resultado").and_then(Value::as_str) != Some(SUCCESS)
        && let Some(error) = last_stderr_line(run, io, stderr_error)
    {
        fields.insert("error".into(), error.into());
    }
    if !fields.contains_key("error") && report_text(&entries).is_none() {
        let error = fields
            .get("acciones_denegadas")
            .and_then(Value::as_array)
            .and_then(|actions| denied_error(actions, &entries))
            .or_else(|| {
                last_stderr_line(run, io, |line| {
                    jetski_permission_denial(line).then(|| line.to_owned())
                })
            });
        if let Some(error) = error {
            fields.insert("error".into(), redact_secrets(&error).into_owned().into());
        }
    }
    Ok((!fields.is_empty()).then_some(SessionMetadata(fields)))
}

fn denied_error(actions: &[Value], entries: &[Value]) -> Option<String> {
    let mut targets = HashMap::new();
    for entry in entries
        .iter()
        .filter(|entry| entry["event"] == "step_update")
    {
        let step = &entry["step_update"];
        let info = &step["tool_info"];
        let error = info["error"]["message"].as_str().or(info["error"].as_str());
        if !error.is_some_and(|error| DENIED_PERMISSION.is_match(error)) {
            continue;
        }
        if let Some(name) = info["name"].as_str().or(step["tool_name"].as_str()) {
            let target = info["parameters"].as_object().and_then(|parameters| {
                parameters
                    .iter()
                    .filter(|(key, _)| {
                        key.eq_ignore_ascii_case("path") || key.eq_ignore_ascii_case("target")
                    })
                    .find_map(|(_, value)| value.as_str().filter(|value| !value.trim().is_empty()))
            });
            targets
                .entry(name)
                .and_modify(|previous| {
                    if *previous != target {
                        *previous = None;
                    }
                })
                .or_insert(target);
        }
    }
    let detail = actions
        .iter()
        .filter_map(|action| action["action"].as_str())
        .filter(|action| !action.trim().is_empty())
        .map(|action| match targets.remove(action).flatten() {
            Some(target) => format!("{HEADLESS_DENIAL}{action} ({target})"),
            None => format!("{HEADLESS_DENIAL}{action}"),
        })
        .collect::<Vec<_>>()
        .join("; ");
    (!detail.is_empty()).then_some(detail)
}

fn jetski_permission_denial(line: &str) -> bool {
    line.starts_with("jetski:") && DENIED_PERMISSION.is_match(line)
}

pub(super) fn is_headless_denial(error: &str) -> bool {
    error.starts_with(HEADLESS_DENIAL) || jetski_permission_denial(error)
}

fn stderr_error(line: &str) -> Option<String> {
    let error = line.strip_prefix(STDERR_ERROR)?.trim();
    let short = serde_json::from_str::<Value>(error)
        .ok()
        .and_then(|error| error["short_error"].as_str().map(str::to_owned));
    Some(short.unwrap_or_else(|| error.to_owned())).filter(|error| !error.is_empty())
}

pub(super) fn final_report(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<String>, AdapterError> {
    Ok(report_text(&stdout_entries(run, io)?).map(str::to_owned))
}

fn report_text(entries: &[Value]) -> Option<&str> {
    entries
        .iter()
        .filter(|entry| entry["event"] == "result")
        .filter_map(|entry| entry["result"]["response"].as_str())
        .rfind(|response| !response.trim().is_empty())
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
    records_conversation(&path, conversation, io).then(|| TranscriptSource {
        identity: "conversation".into(),
        priority: 1,
        location: TranscriptLocation::VendorLookup(path),
    })
}

fn records_conversation(path: &Path, conversation: Uuid, io: &ProviderIo) -> bool {
    io.files.open_immutable_sqlite(path).is_ok_and(|database| {
        database
            .query_row(
                "SELECT count(*) FROM trajectory_meta WHERE cascade_id = ?1",
                [conversation.to_string()],
                |row| row.get::<_, i64>(0),
            )
            .is_ok_and(|matches| matches == 1)
    })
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
                console: None,
            }),
        ));
    }
    if done {
        let error = &info["error"];
        let failed = has_content(error);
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
    let delta = delta.unwrap_or_default();
    let mut text = context.correlation.remove(&id).unwrap_or_default();
    let room = UNREDACTED_TEXT_LIMIT.saturating_sub(text.len());
    text.push_str(&delta[..delta.floor_char_boundary(room)]);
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
        SUCCESS => ResultOutcome::Succeeded,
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
