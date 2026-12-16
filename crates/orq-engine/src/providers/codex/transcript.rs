use std::borrow::Cow;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use orq_core::event::{
    Console, EventBody, INPUT_SUMMARY_LIMIT, Message, ResultOutcome, ResultScope, Speaker, Status,
    StatusState, TEXT_LIMIT, ToolResult, ToolUse, TurnResult,
};
use orq_core::secrets::bounded_text;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::providers::{
    AdapterError, ObservedEvent, ObservedRun, ProviderIo, RECORD_LIMIT, RecordPayload,
    SessionMetadata, TokenCounts, TranscriptContext, TranscriptLocation, TranscriptRecord,
    TranscriptSource, content_text, json_lines, summary,
};

const STDOUT_LIMIT: u64 = 64 << 20;
const ROLLOUTS_PER_DAY: usize = 2;
const THREAD: &str = "thread";
const LIVE_SOURCE: &str = "live_source";

type Bodies = Vec<(String, EventBody)>;

fn thread_started(entry: &Value) -> Option<Uuid> {
    (entry["type"] == "thread.started")
        .then(|| entry["thread_id"].as_str())
        .flatten()
        .and_then(|id| Uuid::parse_str(id).ok())
}

fn stdout_entries(run: &ObservedRun, io: &ProviderIo) -> Result<Vec<Value>, AdapterError> {
    Ok(json_lines(&String::from_utf8_lossy(
        &io.files.read(&run.stdout, STDOUT_LIMIT)?,
    ))
    .collect())
}

fn run_error(entries: &[Value]) -> Option<String> {
    entries
        .iter()
        .rev()
        .find_map(|entry| match entry["type"].as_str() {
            Some("turn.completed") => Some(None),
            Some("turn.failed") => Some(Some(&entry["error"]["message"])),
            Some("error") => Some(Some(&entry["message"])),
            _ => None,
        })
        .flatten()
        .map(text)
        .filter(|error| !error.trim().is_empty())
        .map(str::to_owned)
}

fn usage_tokens(entries: &[Value]) -> Option<Map<String, Value>> {
    let mut counts = TokenCounts::default();
    for entry in entries
        .iter()
        .filter(|entry| entry["type"] == "turn.completed")
    {
        let Some(usage) = entry["usage"].as_object() else {
            continue;
        };
        let cached = usage.get("cached_input_tokens").and_then(Value::as_u64);
        let input = usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .and_then(|total| total.checked_sub(cached.unwrap_or(0)));
        TokenCounts::add(&mut counts.input, input);
        TokenCounts::add(
            &mut counts.output,
            usage.get("output_tokens").and_then(Value::as_u64),
        );
        TokenCounts::add(
            &mut counts.thinking,
            usage.get("reasoning_output_tokens").and_then(Value::as_u64),
        );
        TokenCounts::add(&mut counts.cache_read, cached);
    }
    counts.into_map()
}

pub(super) fn session_metadata(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<SessionMetadata>, AdapterError> {
    let entries = stdout_entries(run, io)?;
    let mut fields = Map::new();
    if let Some(thread) = entries.iter().find_map(thread_started) {
        fields.insert("sesion".into(), json!(thread));
    }
    if let Some(tokens) = usage_tokens(&entries) {
        fields.insert("tokens".into(), tokens.into());
    }
    if let Some(error) = run_error(&entries) {
        fields.insert("error".into(), error.into());
    }
    Ok((!fields.is_empty()).then_some(SessionMetadata(fields)))
}

pub(super) fn final_report(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<String>, AdapterError> {
    Ok(stdout_entries(run, io)?
        .iter()
        .filter(|entry| entry["type"] == "item.completed")
        .filter(|entry| entry["item"]["type"] == "agent_message")
        .filter_map(|entry| entry["item"]["text"].as_str())
        .rfind(|text| !text.trim().is_empty())
        .map(str::to_owned))
}

fn sessions_dir(io: &ProviderIo) -> Option<PathBuf> {
    io.environment
        .var("CODEX_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| io.environment.home().map(|home| home.join(".codex")))
        .filter(|root| root.is_absolute())
        .map(|root| root.join("sessions"))
}

fn starts_thread(path: &Path, thread: Uuid, io: &ProviderIo) -> bool {
    io.files.read(path, RECORD_LIMIT as u64).is_ok_and(|bytes| {
        let first = bytes
            .split(|byte| *byte == b'\n')
            .next()
            .unwrap_or_default();
        serde_json::from_slice::<Value>(first).is_ok_and(|meta| {
            meta["type"] == "session_meta"
                && meta["payload"]["id"]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
                    == Some(thread)
        })
    })
}

fn rollout(run: &ObservedRun, io: &ProviderIo) -> Result<Option<PathBuf>, AdapterError> {
    let thread = run
        .session_id
        .as_deref()
        .and_then(|id| Uuid::parse_str(id).ok());
    let (Some(sessions), Some(thread)) = (sessions_dir(io), thread) else {
        return Ok(None);
    };
    let day = run.started_at.date_naive();
    let mut verified = Vec::new();
    for date in [day.pred_opt(), Some(day), day.succ_opt()]
        .into_iter()
        .flatten()
    {
        let pattern = format!("{}/rollout-*-{thread}.jsonl", date.format("%Y/%m/%d"));
        for path in io.files.find(&sessions, &pattern, ROLLOUTS_PER_DAY)? {
            if starts_thread(&path, thread, io) {
                verified.push(path);
            }
        }
    }
    Ok(match verified.as_slice() {
        [found] => Some(found.clone()),
        _ => None,
    })
}

pub(super) fn sources(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Vec<TranscriptSource>, AdapterError> {
    let mut sources = vec![TranscriptSource {
        identity: "stdout".into(),
        priority: 0,
        location: TranscriptLocation::OwnedLog(run.stdout.clone()),
    }];
    if let Some(rollout) = rollout(run, io)? {
        sources.push(TranscriptSource {
            identity: "rollout".into(),
            priority: 1,
            location: TranscriptLocation::ExternalJsonl(rollout),
        });
    }
    Ok(sources)
}

fn message(speaker: Speaker, text: &str, provisional: bool) -> Option<EventBody> {
    (!text.trim().is_empty()).then(|| {
        EventBody::Message(Message {
            speaker,
            text: bounded_text(text, TEXT_LIMIT),
            provisional,
        })
    })
}

fn status(state: StatusState) -> EventBody {
    EventBody::Status(Status {
        state,
        detail: None,
    })
}

fn turn(outcome: ResultOutcome, summary: &Value) -> EventBody {
    EventBody::Result(TurnResult {
        scope: ResultScope::Turn,
        outcome,
        summary: summary.as_str().map(|text| bounded_text(text, TEXT_LIMIT)),
        exit_code: None,
    })
}

fn tool_use(call_id: &str, name: &str, input: &str, is_command: bool) -> EventBody {
    let input_summary = bounded_text(input, INPUT_SUMMARY_LIMIT);
    EventBody::ToolUse(ToolUse {
        call_id: bounded_text(call_id, TEXT_LIMIT),
        name: bounded_text(name, TEXT_LIMIT),
        console: is_command.then(|| Console {
            command: input_summary.clone(),
            description: None,
            background: false,
        }),
        input_summary,
    })
}

fn tool_result(call_id: &str, output: &str, is_error: bool) -> EventBody {
    EventBody::ToolResult(ToolResult {
        call_id: bounded_text(call_id, TEXT_LIMIT),
        output: bounded_text(output, TEXT_LIMIT),
        is_error,
    })
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

struct Call<'a> {
    name: Cow<'a, str>,
    input: Cow<'a, str>,
    output: Cow<'a, str>,
    failed: bool,
}

fn call(item: &Value) -> Option<Call<'_>> {
    let rejected = matches!(item["status"].as_str(), Some("failed" | "declined"));
    let kind = item["type"].as_str()?;
    Some(match kind {
        "command_execution" => Call {
            name: kind.into(),
            input: text(&item["command"]).into(),
            output: text(&item["aggregated_output"]).into(),
            failed: rejected || item["exit_code"].as_i64().is_some_and(|code| code != 0),
        },
        "mcp_tool_call" => Call {
            name: format!("{}.{}", text(&item["server"]), text(&item["tool"])).into(),
            input: summary(&item["arguments"]).into(),
            output: item["error"]["message"].as_str().map_or_else(
                || content_text(&item["result"]["content"]).into(),
                Cow::Borrowed,
            ),
            failed: rejected || !item["error"].is_null(),
        },
        "file_change" => Call {
            name: kind.into(),
            input: item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|change| format!("{} {}", text(&change["kind"]), text(&change["path"])))
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
            output: "".into(),
            failed: rejected,
        },
        "web_search" => Call {
            name: kind.into(),
            input: text(&item["query"]).into(),
            output: "".into(),
            failed: false,
        },
        _ => return None,
    })
}

fn item(entry: &Value, key: String) -> Bodies {
    let item = &entry["item"];
    let completed = entry["type"] == "item.completed";
    let speaker = match item["type"].as_str() {
        Some("agent_message") => Some((Speaker::Assistant, &item["text"])),
        Some("error") => Some((Speaker::System, &item["message"])),
        _ => None,
    };
    if let Some((speaker, content)) = speaker {
        return message(speaker, text(content), !completed)
            .map(|body| (key, body))
            .into_iter()
            .collect();
    }
    let Some(call) = call(item) else {
        return Vec::new();
    };
    let call_id = text(&item["id"]);
    let body = tool_use(
        call_id,
        &call.name,
        &call.input,
        item["type"] == "command_execution",
    );
    let mut bodies = vec![(key.clone(), body)];
    if completed {
        bodies.push((
            format!("{key}:result"),
            tool_result(call_id, &call.output, call.failed),
        ));
    }
    bodies
}

fn response_item(payload: &Value, key: String) -> Option<(String, EventBody)> {
    let call_id = payload["call_id"].as_str();
    let body = match payload["type"].as_str()? {
        "message" => {
            let speaker = match payload["role"].as_str()? {
                "user" => Speaker::User,
                "assistant" => Speaker::Assistant,
                _ => return None,
            };
            message(speaker, &content_text(&payload["content"]), false)?
        }
        "function_call" => {
            let arguments = payload["arguments"]
                .as_str()
                .and_then(|arguments| serde_json::from_str(arguments).ok())
                .unwrap_or_else(|| payload["arguments"].clone());
            tool_use(
                call_id?,
                text(&payload["name"]),
                &summary(&arguments),
                false,
            )
        }
        "custom_tool_call" => tool_use(
            call_id?,
            text(&payload["name"]),
            &summary(&payload["input"]),
            false,
        ),
        "function_call_output" | "custom_tool_call_output" => {
            tool_result(call_id?, &content_text(&payload["output"]), false)
        }
        _ => return None,
    };
    Some((key, body))
}

fn task_event(payload: &Value) -> Option<EventBody> {
    Some(match payload["type"].as_str()? {
        "task_started" => status(StatusState::Running),
        "task_complete" => turn(ResultOutcome::Succeeded, &payload["last_agent_message"]),
        "turn_aborted" => turn(ResultOutcome::Canceled, &payload["reason"]),
        _ => return None,
    })
}

fn remember_thread(context: &mut TranscriptContext, thread: Option<Uuid>) {
    if let Some(thread) = thread {
        context
            .correlation
            .insert(THREAD.into(), thread.to_string());
    }
}

fn shadowed_by_live_source(record: &TranscriptRecord, context: &TranscriptContext) -> bool {
    context
        .correlation
        .get(LIVE_SOURCE)
        .is_some_and(|live| *live != record.source)
}

fn provisional(body: &EventBody) -> bool {
    matches!(
        body,
        EventBody::Message(Message {
            provisional: true,
            ..
        })
    )
}

fn key(record: &TranscriptRecord, context: &TranscriptContext, native: Option<String>) -> String {
    match (context.correlation.get(THREAD), native) {
        (Some(thread), Some(native)) => format!("{thread}:{native}"),
        _ => format!("{}:{}", record.source, record.offset),
    }
}

pub(super) fn normalize(
    record: &TranscriptRecord,
    context: &mut TranscriptContext,
) -> Vec<ObservedEvent> {
    let RecordPayload::Json(entry) = &record.payload else {
        return Vec::new();
    };
    let payload = &entry["payload"];
    let ordinal = entry["ordinal"].as_u64().map(|ordinal| ordinal.to_string());
    let bodies: Bodies = match entry["type"].as_str() {
        Some("thread.started") => {
            let thread = thread_started(entry);
            if thread.is_some() {
                context
                    .correlation
                    .insert(LIVE_SOURCE.into(), record.source.clone());
            }
            remember_thread(context, thread);
            let key = key(record, context, Some("thread.started".into()));
            vec![(key, status(StatusState::Running))]
        }
        Some("turn.completed") => vec![(
            key(record, context, None),
            turn(ResultOutcome::Succeeded, &Value::Null),
        )],
        Some("turn.failed") => vec![(
            key(record, context, None),
            turn(ResultOutcome::Failed, &entry["error"]["message"]),
        )],
        Some("error") => message(Speaker::System, text(&entry["message"]), false)
            .map(|body| (key(record, context, None), body))
            .into_iter()
            .collect(),
        Some("item.started" | "item.updated" | "item.completed") => {
            let native = entry["item"]["id"].as_str().map(str::to_owned);
            item(entry, key(record, context, native))
        }
        Some("session_meta") => {
            remember_thread(
                context,
                payload["id"]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok()),
            );
            Vec::new()
        }
        Some("response_item" | "event_msg") if shadowed_by_live_source(record, context) => {
            Vec::new()
        }
        Some("response_item") => response_item(payload, key(record, context, ordinal))
            .into_iter()
            .collect(),
        Some("event_msg") => task_event(payload)
            .map(|body| (key(record, context, ordinal), body))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    let timestamp = entry["timestamp"]
        .as_str()
        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
        .map(|time| time.with_timezone(&Utc));
    bodies
        .into_iter()
        .map(|(id, body)| ObservedEvent {
            dedup_key: if provisional(&body) {
                format!("{}:{}", record.source, record.offset)
            } else {
                id.clone()
            },
            event: context.event(id, timestamp, body),
        })
        .collect()
}
