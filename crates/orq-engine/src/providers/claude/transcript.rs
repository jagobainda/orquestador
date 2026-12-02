use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use orq_core::event::{
    EventBody, INPUT_SUMMARY_LIMIT, Message, ResultOutcome, ResultScope, Speaker, Status,
    StatusState, TEXT_LIMIT, ToolResult, ToolUse, TurnResult,
};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::providers::{
    AdapterError, ObservedEvent, ObservedRun, ProviderIo, RecordPayload, SessionMetadata,
    TranscriptContext, TranscriptLocation, TranscriptRecord, TranscriptSource, bounded_text,
};

const STDOUT_LIMIT: u64 = 64 << 20;
const SLUG_LIMIT: usize = 200;
const SUBAGENT_LIMIT: usize = 64;
pub(super) const CORRELATION_LIMIT: usize = 4096;
const SUBAGENT_TOOLS: [&str; 2] = ["Agent", "Task"];
const TASK_EVENTS: [&str; 2] = ["task_started", "task_notification"];

struct Child {
    agent_id: String,
    parent_agent_id: String,
}

pub(super) fn json_lines(text: &str) -> impl DoubleEndedIterator<Item = Value> + '_ {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
}

pub(super) fn session_metadata(
    run: &ObservedRun,
    io: &ProviderIo,
) -> Result<Option<SessionMetadata>, AdapterError> {
    let stdout = io.files.read(&run.stdout, STDOUT_LIMIT)?;
    let mut metadata = Map::new();
    for event in json_lines(&String::from_utf8_lossy(&stdout)) {
        if event["type"] != "system" || event["subtype"] != "init" {
            continue;
        }
        for (key, field) in [("sesion", "session_id"), ("modelo", "model")] {
            if let Some(value) = event[field].as_str().filter(|value| !value.is_empty()) {
                metadata.entry(key).or_insert_with(|| value.into());
            }
        }
    }
    Ok((!metadata.is_empty()).then_some(SessionMetadata(metadata)))
}

pub(super) fn project_slug(cwd: &str) -> Option<String> {
    let slug: String = cwd
        .encode_utf16()
        .map(|unit| match char::from_u32(unit.into()) {
            Some(character) if character.is_ascii_alphanumeric() => character,
            _ => '-',
        })
        .collect();
    (slug.len() <= SLUG_LIMIT).then_some(slug)
}

fn projects_dir(io: &ProviderIo) -> Option<PathBuf> {
    io.environment
        .var("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| io.environment.home().map(|home| home.join(".claude")))
        .filter(|root| root.is_absolute())
        .map(|root| root.join("projects"))
}

fn session_transcript(run: &ObservedRun, io: &ProviderIo) -> Result<Option<PathBuf>, AdapterError> {
    let session = run
        .session_id
        .as_deref()
        .and_then(|id| Uuid::parse_str(id).ok());
    let (Some(projects), Some(session)) = (projects_dir(io), session) else {
        return Ok(None);
    };
    let file = format!("{session}.jsonl");
    if let Some(slug) = run.cwd.to_str().and_then(project_slug)
        && let [found] = io
            .files
            .find(&projects, &format!("{slug}/{file}"), 1)?
            .as_slice()
    {
        return Ok(Some(found.clone()));
    }
    Ok(
        match io
            .files
            .find(&projects, &format!("*/{file}"), 2)?
            .as_slice()
        {
            [found] => Some(found.clone()),
            _ => None,
        },
    )
}

fn subagent_sources(
    transcript: &Path,
    io: &ProviderIo,
) -> Result<Vec<TranscriptSource>, AdapterError> {
    let found = io.files.find(
        &transcript.with_extension(""),
        "subagents/agent-*.jsonl",
        SUBAGENT_LIMIT,
    )?;
    Ok(found
        .into_iter()
        .filter_map(|path| {
            let id = path
                .file_stem()?
                .to_str()?
                .strip_prefix("agent-")?
                .to_owned();
            (!id.is_empty()
                && id
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric()))
            .then(|| TranscriptSource {
                identity: format!("subagent:{id}"),
                priority: 2,
                location: TranscriptLocation::ExternalJsonl(path),
            })
        })
        .collect())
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
    if let Some(transcript) = session_transcript(run, io)? {
        let subagents = subagent_sources(&transcript, io)?;
        sources.push(TranscriptSource {
            identity: "session".into(),
            priority: 1,
            location: TranscriptLocation::ExternalJsonl(transcript),
        });
        sources.extend(subagents);
    }
    Ok(sources)
}

fn key(kind: &str, call: &str) -> String {
    format!("{kind}:{call}")
}

fn remember(context: &mut TranscriptContext, key: String, value: &str) {
    if context.correlation.len() < CORRELATION_LIMIT || context.correlation.contains_key(&key) {
        context.correlation.insert(key, value.to_owned());
    }
}

fn link(context: &mut TranscriptContext, call: &str, task: &str) {
    remember(context, key("task", call), task);
    let spawning_call = key("agent", task);
    if !context.correlation.contains_key(&spawning_call) {
        remember(context, spawning_call, call);
    }
}

fn child(task: Option<&str>, call: Option<&str>, context: &TranscriptContext) -> Option<Child> {
    let call = call
        .map(str::to_owned)
        .or_else(|| task.and_then(|task| context.correlation.get(&key("agent", task)).cloned()));
    let linked = |kind| {
        call.as_ref()
            .and_then(|call| context.correlation.get(&key(kind, call)).cloned())
    };
    let task = task
        .map(str::to_owned)
        .or_else(|| linked("task"))
        .or_else(|| call.clone())?;
    let agent_id = format!("task:{task}");
    (agent_id != context.agent_id).then(|| Child {
        agent_id,
        parent_agent_id: linked("caller").unwrap_or_else(|| context.agent_id.clone()),
    })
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

fn summary(input: &Value) -> String {
    if let Some(fields) = input.as_object()
        && fields.len() == 1
        && let Some(Value::String(only)) = fields.values().next()
    {
        return only.clone();
    }
    input.to_string()
}

fn tool_use(block: &Value, caller: &str, context: &mut TranscriptContext) -> Option<EventBody> {
    let call_id = block["id"].as_str()?;
    let name = block["name"].as_str().unwrap_or_default();
    if SUBAGENT_TOOLS.contains(&name) {
        remember(context, key("caller", call_id), caller);
    }
    Some(EventBody::ToolUse(ToolUse {
        call_id: bounded_text(call_id, TEXT_LIMIT),
        name: bounded_text(name, TEXT_LIMIT),
        input_summary: bounded_text(&summary(&block["input"]), INPUT_SUMMARY_LIMIT),
    }))
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn tool_result(entry: &Value, block: &Value, context: &mut TranscriptContext) -> Option<EventBody> {
    let call_id = block["tool_use_id"].as_str()?;
    if let Some(task) = [&entry["tool_use_result"], &entry["toolUseResult"]]
        .into_iter()
        .find_map(|launch| launch["agentId"].as_str())
    {
        link(context, call_id, task);
    }
    Some(EventBody::ToolResult(ToolResult {
        call_id: bounded_text(call_id, TEXT_LIMIT),
        output: bounded_text(&result_text(&block["content"]), TEXT_LIMIT),
        is_error: block["is_error"].as_bool().unwrap_or(false),
    }))
}

fn blocks(
    entry: &Value,
    speaker: Speaker,
    id: &str,
    caller: &str,
    context: &mut TranscriptContext,
) -> Vec<(String, EventBody)> {
    let content = &entry["message"]["content"];
    if let Some(text) = content.as_str() {
        return message(speaker, text)
            .map(|body| vec![(format!("{id}:0"), body)])
            .unwrap_or_default();
    }
    let mut bodies = Vec::new();
    for (index, block) in content.as_array().into_iter().flatten().enumerate() {
        let body = match block["type"].as_str() {
            Some("text") => block["text"]
                .as_str()
                .and_then(|text| message(speaker, text)),
            Some("tool_use") => tool_use(block, caller, context),
            Some("tool_result") => tool_result(entry, block, context),
            _ => None,
        };
        bodies.extend(body.map(|body| (format!("{id}:{index}"), body)));
    }
    bodies
}

fn turn_result(entry: &Value) -> EventBody {
    let failed = entry["is_error"].as_bool().unwrap_or(false)
        || entry["subtype"]
            .as_str()
            .is_some_and(|subtype| subtype.starts_with("error"));
    EventBody::Result(TurnResult {
        scope: ResultScope::Turn,
        outcome: if failed {
            ResultOutcome::Failed
        } else {
            ResultOutcome::Succeeded
        },
        summary: entry["result"]
            .as_str()
            .map(|text| bounded_text(text, TEXT_LIMIT)),
        exit_code: None,
    })
}

fn status(entry: &Value, subtype: &str) -> Option<EventBody> {
    let state = match (
        subtype,
        entry["state"].as_str().or(entry["status"].as_str()),
    ) {
        ("init" | "task_started", _) | ("session_state_changed", Some("running")) => {
            StatusState::Running
        }
        ("session_state_changed", Some("requires_action")) => StatusState::AwaitingInput,
        ("session_state_changed", Some("idle")) => StatusState::Idle,
        ("task_notification", Some("completed")) => StatusState::Completed,
        ("task_notification", Some("failed")) => StatusState::Failed,
        ("task_notification", Some("stopped")) => StatusState::Canceled,
        ("task_notification", _) => StatusState::Unknown,
        _ => return None,
    };
    Some(EventBody::Status(Status {
        state,
        detail: ["summary", "description"]
            .into_iter()
            .find_map(|field| entry[field].as_str())
            .map(|text| bounded_text(text, TEXT_LIMIT)),
    }))
}

pub(super) fn normalize(
    record: &TranscriptRecord,
    context: &mut TranscriptContext,
) -> Vec<ObservedEvent> {
    let RecordPayload::Json(entry) = &record.payload else {
        return Vec::new();
    };
    let id = entry["uuid"]
        .as_str()
        .and_then(|uuid| Uuid::parse_str(uuid).ok())
        .map_or_else(
            || format!("{}:{}", record.source, record.offset),
            |uuid| uuid.to_string(),
        );
    let timestamp = entry["timestamp"]
        .as_str()
        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
        .map(|time| time.with_timezone(&Utc));
    let (task, call) = match entry["subtype"].as_str() {
        Some(subtype) if TASK_EVENTS.contains(&subtype) => {
            (entry["task_id"].as_str(), entry["tool_use_id"].as_str())
        }
        _ => (
            record
                .source
                .strip_prefix("subagent:")
                .or(entry["agent_id"].as_str())
                .or(entry["agentId"].as_str()),
            entry["parent_tool_use_id"].as_str(),
        ),
    };
    if let (Some(task), Some(call)) = (task, call) {
        link(context, call, task);
    }
    let child = child(task, call, context);
    let caller = child
        .as_ref()
        .map_or_else(|| context.agent_id.clone(), |child| child.agent_id.clone());
    let bodies = match (entry["type"].as_str(), entry["subtype"].as_str()) {
        (Some("assistant"), _) => blocks(entry, Speaker::Assistant, &id, &caller, context),
        (Some("user"), _) => blocks(entry, Speaker::User, &id, &caller, context),
        (Some("result"), _) => vec![(id.clone(), turn_result(entry))],
        (Some("system"), Some(subtype)) => status(entry, subtype)
            .map(|body| (id.clone(), body))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    let model = entry["message"]["model"].as_str();
    bodies
        .into_iter()
        .map(|(id, body)| {
            let mut event = context.event(id.clone(), timestamp, body);
            if let Some(child) = &child {
                event.agent_id = child.agent_id.clone();
                event.parent_agent_id = Some(child.parent_agent_id.clone());
                event.role = None;
                event.model = model.map(str::to_owned);
                event.effort = None;
            }
            ObservedEvent {
                dedup_key: id,
                event,
            }
        })
        .collect()
}
