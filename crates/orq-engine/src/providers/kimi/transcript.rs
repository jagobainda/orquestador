use std::path::{Path, PathBuf};

use chrono::DateTime;
use orq_core::event::{
    EventBody, INPUT_SUMMARY_LIMIT, Message, ResultOutcome, ResultScope, Speaker, TEXT_LIMIT,
    ToolResult, ToolUse, TurnResult,
};
use orq_core::secrets::bounded_text;
use serde_json::{Map, Value, json};

use crate::providers::{
    AdapterError, ObservedEvent, ObservedRun, ProviderIo, RecordPayload, SessionMetadata,
    TokenCounts, TranscriptContext, TranscriptLocation, TranscriptRecord, TranscriptSource,
    WorkerExit, content_text, is_quota_error, json_lines, last_stderr_line, summary,
};

const STDOUT_LIMIT: u64 = 64 << 20;
const WIRE_LIMIT: u64 = 64 << 20;
const STATE_LIMIT: u64 = 1 << 20;
const SESSION_ID_CHARS: usize = 128;
const UNCACHED_INPUT_KEYS: [&str; 2] = ["inputOther", "inputCacheCreation"];

fn stdout_entries(run: &ObservedRun, io: &ProviderIo) -> Result<Vec<Value>, AdapterError> {
    Ok(json_lines(&String::from_utf8_lossy(
        &io.files.read(&run.stdout, STDOUT_LIMIT)?,
    ))
    .collect())
}

fn resume_hint(entries: &[Value]) -> Option<String> {
    entries
        .iter()
        .rfind(|entry| entry["type"] == "session.resume_hint")
        .and_then(|entry| entry["session_id"].as_str())
        .filter(|session| !session.is_empty())
        .map(str::to_owned)
}

fn safe_session(session: &str) -> bool {
    session.len() <= SESSION_ID_CHARS
        && session
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character))
}

fn wires(session: &str, io: &ProviderIo) -> Result<Vec<PathBuf>, AdapterError> {
    let root = io
        .environment
        .var("KIMI_CODE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| io.environment.home().map(|home| home.join(".kimi-code")))
        .filter(|root| root.is_absolute());
    match root {
        Some(root) if safe_session(session) => io.files.find(
            &root.join("sessions"),
            &format!("*/{session}/agents/main/wire.jsonl"),
            2,
        ),
        _ => Ok(Vec::new()),
    }
}

fn wire_metadata(fields: &mut Map<String, Value>, wire: &[u8]) {
    let mut counts = TokenCounts::default();
    for entry in json_lines(&String::from_utf8_lossy(wire)) {
        match entry["type"].as_str() {
            Some("profile.bind") => {
                for (key, field) in [
                    ("modelo", "modelAlias"),
                    ("esfuerzo", "thinkingEffort"),
                    ("perfil", "profileName"),
                    ("herramientas", "activeToolNames"),
                    ("herramientas_denegadas", "disallowedTools"),
                ] {
                    fields.insert(key.into(), entry[field].clone());
                }
                fields.insert(
                    "agents_md".into(),
                    json!(
                        entry["agentsMdPaths"]
                            .as_array()
                            .is_some_and(|paths| !paths.is_empty())
                    ),
                );
            }
            Some("permission.set_mode") => {
                fields.insert("modo_permisos".into(), entry["mode"].clone());
            }
            Some("usage.record") => {
                let Some(usage) = entry["usage"].as_object() else {
                    continue;
                };
                let mut input = None;
                for key in UNCACHED_INPUT_KEYS {
                    TokenCounts::add(&mut input, usage.get(key).and_then(Value::as_u64));
                }
                TokenCounts::add(&mut counts.input, input);
                TokenCounts::add(
                    &mut counts.output,
                    usage.get("output").and_then(Value::as_u64),
                );
                TokenCounts::add(
                    &mut counts.cache_read,
                    usage.get("inputCacheRead").and_then(Value::as_u64),
                );
            }
            _ => {}
        }
    }
    if let Some(tokens) = counts.into_map() {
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
    if let Some(session) = resume_hint(&stdout_entries(run, io)?) {
        fields.insert("sesion".into(), json!(session));
        if let Some(wire) = wires(&session, io)?.first() {
            wire_metadata(&mut fields, &io.files.read(wire, WIRE_LIMIT)?);
        }
    }
    let failed = run
        .outcome
        .as_ref()
        .is_some_and(|outcome| outcome.state != WorkerExit::Terminado);
    if failed
        && let Some(error) = last_stderr_line(run, io, |line| {
            is_quota_error(line).then(|| line.to_owned())
        })
    {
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
        .filter(|entry| entry["role"] == "assistant")
        .filter_map(|entry| entry["content"].as_str())
        .rfind(|content| !content.trim().is_empty())
        .map(str::to_owned))
}

fn verified(wire: &Path, session: &str, run: &ObservedRun, io: &ProviderIo) -> bool {
    let state = wire
        .ancestors()
        .nth(3)
        .map(|dir| dir.join("state.json"))
        .and_then(|path| io.files.read(&path, STATE_LIMIT).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_default();
    state["id"] == session && state["cwd"].as_str().map(Path::new) == Some(run.cwd.as_path())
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
    let session = stdout_entries(run, io)
        .ok()
        .and_then(|entries| resume_hint(&entries))
        .filter(|hint| {
            run.session_id
                .as_ref()
                .is_none_or(|session| session == hint)
        });
    if let Some(session) = session
        && let [wire] = wires(&session, io)?.as_slice()
        && verified(wire, &session, run, io)
    {
        sources.push(TranscriptSource {
            identity: "wire".into(),
            priority: 1,
            location: TranscriptLocation::ExternalJsonl(wire.clone()),
        });
    }
    Ok(sources)
}

fn message(speaker: Speaker, text: &str) -> Option<EventBody> {
    (!text.trim().is_empty()).then(|| {
        EventBody::Message(Message {
            speaker,
            text: bounded_text(text, TEXT_LIMIT),
            provisional: false,
        })
    })
}

fn tool_use(call_id: &str, name: &Value, input: &Value) -> (String, EventBody) {
    (
        format!("tool:{call_id}"),
        EventBody::ToolUse(ToolUse {
            call_id: bounded_text(call_id, TEXT_LIMIT),
            name: bounded_text(name.as_str().unwrap_or_default(), TEXT_LIMIT),
            input_summary: bounded_text(&summary(input), INPUT_SUMMARY_LIMIT),
            console: None,
        }),
    )
}

fn tool_result(call_id: &str, output: &Value, is_error: bool) -> (String, EventBody) {
    (
        format!("tool:{call_id}:result"),
        EventBody::ToolResult(ToolResult {
            call_id: bounded_text(call_id, TEXT_LIMIT),
            output: bounded_text(&content_text(output), TEXT_LIMIT),
            is_error,
        }),
    )
}

fn assistant(entry: &Value, key: String) -> Vec<(String, EventBody)> {
    let calls = entry["tool_calls"].as_array().into_iter().flatten();
    message(Speaker::Assistant, &content_text(&entry["content"]))
        .map(|body| (key, body))
        .into_iter()
        .chain(calls.filter_map(|call| {
            let function = &call["function"];
            let arguments = function["arguments"]
                .as_str()
                .and_then(|arguments| serde_json::from_str(arguments).ok())
                .unwrap_or_else(|| function["arguments"].clone());
            Some(tool_use(
                call["id"].as_str()?,
                &function["name"],
                &arguments,
            ))
        }))
        .collect()
}

fn loop_event(event: &Value) -> Option<(String, EventBody)> {
    let call_id = event["toolCallId"].as_str()?;
    match event["type"].as_str()? {
        "tool.call" => Some(tool_use(call_id, &event["name"], &event["args"])),
        "tool.result" => {
            let result = &event["result"];
            Some(tool_result(
                call_id,
                &result["output"],
                result["isError"] == true,
            ))
        }
        _ => None,
    }
}

fn turn_ended(entry: &Value) -> Option<EventBody> {
    let outcome = match entry["reason"].as_str()? {
        "completed" => ResultOutcome::Succeeded,
        "cancelled" | "canceled" => ResultOutcome::Canceled,
        _ => ResultOutcome::Failed,
    };
    Some(EventBody::Result(TurnResult {
        scope: ResultScope::Turn,
        outcome,
        summary: None,
        exit_code: None,
    }))
}

pub(super) fn normalize(
    record: &TranscriptRecord,
    context: &mut TranscriptContext,
) -> Vec<ObservedEvent> {
    let RecordPayload::Json(entry) = &record.payload else {
        return Vec::new();
    };
    let key = format!("{}:{}", record.source, record.offset);
    let bodies = match (entry["role"].as_str(), entry["type"].as_str()) {
        (Some("assistant"), _) => assistant(entry, key),
        (Some("tool"), _) => entry["tool_call_id"]
            .as_str()
            .map(|call_id| tool_result(call_id, &entry["content"], false))
            .into_iter()
            .collect(),
        (None, Some("context.append_loop_event")) => {
            loop_event(&entry["event"]).into_iter().collect()
        }
        (None, Some("turn.prompt")) => message(Speaker::User, &content_text(&entry["input"]))
            .map(|body| (key, body))
            .into_iter()
            .collect(),
        (None, Some("turn.ended")) => turn_ended(entry)
            .map(|body| (key, body))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    let timestamp = entry["time"]
        .as_i64()
        .and_then(DateTime::from_timestamp_millis);
    bodies
        .into_iter()
        .map(|(id, body)| ObservedEvent {
            dedup_key: id.clone(),
            event: context.event(id, timestamp, body),
        })
        .collect()
}
