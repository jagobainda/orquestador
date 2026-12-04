use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use orq_core::event::{Event, EventBody, Message, Speaker, TEXT_LIMIT};
use orq_core::projection::{RunState, WorkerRole};
use orq_core::secrets::bounded_text;
use orq_engine::providers::claude::Adapter;
use orq_engine::providers::claude::transcript::{CONSOLE_TOOLS, SUBAGENT_TOOLS};
use orq_engine::providers::{ProviderAdapter, RecordPayload, TranscriptRecord};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::ChildStdout;
use uuid::Uuid;

use super::session::{PAUSE_HOOK, PAUSE_REASON, Shared, State};
use crate::host::{
    BrokerDecision, CanUseToolRequest, ControlReply, HostKind, HostObservation, LaunchLink,
    SessionRef, TaskLink,
};

const LINE_LIMIT: u64 = 16 << 20;
const SOURCE: &str = "stdout";
const SENSITIVE_FIELDS: [&str; 4] = [
    "account",
    "stored_login_organization_uuid",
    "messaging_socket_path",
    "output_file",
];
const AGENT_CALL_LIMIT: usize = 4096;
const SKILL_EVENT_ID: &str = "skill:orquestador";
const SKILL_LOADED: &str = "Skill orquestador cargada.";
const BYPASS_EVENT_ID: &str = "system:bypass-degraded";
const BYPASS_DEGRADED: &str = "El modo sin confirmaciones está deshabilitado por una política de Claude Code; esta sesión pedirá permisos.";
const UNSUPPORTED_REQUEST: &str = "Solicitud de control no admitida.";
const LAUNCH_EXECUTABLE: &str = "orq";
const LAUNCH_SUBCOMMAND: &str = "lanzar";
const META_FLAG: &str = "--meta";
const META_ASSIGNMENT: &str = "--meta=";
const PLAN_TASK_SCAN: usize = 160;
const PLAN_TASK_LIMIT: usize = 128;

type Routed = (Vec<HostObservation>, Option<Vec<u8>>);

pub(super) struct AgentCall {
    parent_agent_id: String,
    role: Option<WorkerRole>,
    plan_task_id: Option<String>,
}

pub(super) async fn read(stdout: ChildStdout, shared: Arc<Shared>) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut offset = 0;
    while let Ok(Some(consumed)) = next_line(&mut reader, &mut line).await {
        if let Ok(entry) = serde_json::from_slice(&line) {
            shared.dispatch(entry, offset).await;
        }
        offset += consumed;
    }
}

async fn next_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> io::Result<Option<u64>> {
    line.clear();
    let read = (&mut *reader)
        .take(LINE_LIMIT + 1)
        .read_until(b'\n', line)
        .await? as u64;
    if read == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') || read <= LINE_LIMIT {
        return Ok(Some(read));
    }
    line.clear();
    eprintln!("Se descartó una línea de Claude Code de más de 16 MiB.");
    Ok(Some(read + discard_line(reader).await?))
}

async fn discard_line(reader: &mut (impl AsyncBufRead + Unpin)) -> io::Result<u64> {
    let mut discarded = 0;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(discarded);
        }
        let end = available.iter().position(|byte| *byte == b'\n');
        let length = end.map_or(available.len(), |end| end + 1);
        reader.consume(length);
        discarded += length as u64;
        if end.is_some() {
            return Ok(discarded);
        }
    }
}

impl Shared {
    async fn dispatch(&self, mut entry: Value, offset: u64) {
        scrub(&mut entry);
        let (observations, reply) = self.route(entry, offset);
        if let Some(reply) = reply {
            let _ = self.send_control(reply).await;
        }
        for observation in observations {
            self.observe(observation).await;
        }
    }

    fn route(&self, mut entry: Value, offset: u64) -> Routed {
        match entry["type"].as_str() {
            Some("control_response") => {
                self.resolve(entry["response"].take());
                (Vec::new(), None)
            }
            Some("control_request") => self.control_request(entry),
            Some("control_cancel_request") => {
                let closed = entry["request_id"]
                    .as_str()
                    .and_then(|id| self.broker().withdraw(id));
                (
                    closed
                        .map(HostObservation::InteractionClosed)
                        .into_iter()
                        .collect(),
                    None,
                )
            }
            kind => {
                if kind == Some("result") {
                    self.results.send_modify(|count| *count += 1);
                }
                let session_id = self.session_id;
                (self.state().observe(entry, offset, session_id), None)
            }
        }
    }

    fn resolve(&self, mut response: Value) {
        let Some(id) = response["request_id"].as_str() else {
            return;
        };
        let Some(sender) = self.state().requests.remove(id) else {
            return;
        };
        let success = response["subtype"] == "success";
        let _ = sender.send(success.then(|| response["response"].take()));
    }

    fn control_request(&self, mut entry: Value) -> Routed {
        let Some(request_id) = entry["request_id"].as_str().map(str::to_owned) else {
            return (Vec::new(), None);
        };
        match entry["request"]["subtype"].as_str() {
            Some("can_use_tool") => {}
            Some("hook_callback") => {
                let reply = ControlReply {
                    request_id,
                    response: self.state().hook_output(&entry["request"]),
                };
                return (Vec::new(), Some(control_success(&reply)));
            }
            _ => {
                return (
                    Vec::new(),
                    Some(control_error(&request_id, UNSUPPORTED_REQUEST)),
                );
            }
        }
        let request = CanUseToolRequest {
            request_id,
            request: entry["request"].take(),
        };
        let decision = self.broker().open(request);
        match decision {
            BrokerDecision::Open(interaction) => {
                (vec![HostObservation::InteractionOpened(interaction)], None)
            }
            BrokerDecision::Reply(reply) => (Vec::new(), Some(control_success(&reply))),
        }
    }
}

impl State {
    fn observe(&mut self, entry: Value, offset: u64, session_id: Uuid) -> Vec<HostObservation> {
        let mut observations = Vec::new();
        match (entry["type"].as_str(), entry["subtype"].as_str()) {
            (Some("system"), Some("session_state_changed")) => {
                return self.session_state(&entry).into_iter().collect();
            }
            (Some("user"), _) if self.is_own(&entry) => return observations,
            (Some("user"), _) if is_expansion(&entry) => {
                return self.skill_loaded().into_iter().collect();
            }
            (Some("system"), Some("init")) => {
                observations.extend(self.init(&entry, session_id));
                observations.extend(self.bypass_warning(&entry, session_id));
            }
            (Some("system"), Some("task_started")) => {
                self.track_task(&entry);
                observations.extend(self.task_link(&entry));
            }
            (Some("system"), Some("task_notification")) => self.track_task(&entry),
            (Some("system"), Some("background_tasks_changed")) => self.track_background(&entry),
            _ => {}
        }
        observations.extend(self.transcript(entry, offset));
        observations
    }

    fn session_state(&mut self, entry: &Value) -> Option<HostObservation> {
        let state = match entry["state"].as_str()? {
            "running" => RunState::Running,
            "requires_action" => RunState::AwaitingInput,
            "idle" => RunState::Idle,
            _ => return None,
        };
        if state == RunState::Idle {
            self.end_idle_turn();
        }
        if self.stopping || self.finished || state == self.run {
            return None;
        }
        self.run = state;
        (!self.paused).then_some(HostObservation::State(state))
    }

    fn hook_output(&self, request: &Value) -> Value {
        let input = &request["input"];
        let denied = self.paused
            && request["callback_id"] == PAUSE_HOOK
            && (!input["agent_id"].is_string()
                || input["tool_name"].as_str().is_some_and(|tool| {
                    SUBAGENT_TOOLS.contains(&tool)
                        || launch_words(tool, &input["tool_input"]).is_some()
                }));
        if !denied {
            return json!({});
        }
        json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": PAUSE_REASON,
        }})
    }

    pub(super) fn is_working(&self) -> bool {
        !self.foreground_agents.is_empty()
            || !self.background_agents.is_empty()
            || !self.pending_calls.is_empty()
    }

    fn end_idle_turn(&mut self) {
        self.foreground_agents.clear();
        self.pending_calls.clear();
    }

    fn track_task(&mut self, entry: &Value) {
        let Some(task_id) = entry["task_id"].as_str() else {
            return;
        };
        if entry["subtype"] == "task_notification" {
            self.foreground_agents.remove(task_id);
            self.background_agents.remove(task_id);
            return;
        }
        if entry["task_type"] == "local_bash" {
            return;
        }
        let agents = if entry["is_backgrounded"] == true {
            &mut self.background_agents
        } else {
            &mut self.foreground_agents
        };
        if agents.len() < AGENT_CALL_LIMIT {
            agents.insert(task_id.into());
        }
    }

    fn track_background(&mut self, entry: &Value) {
        self.background_agents = entry["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|task| task["task_type"] != "local_bash")
            .filter_map(|task| task["task_id"].as_str())
            .take(AGENT_CALL_LIMIT)
            .map(str::to_owned)
            .collect();
        self.foreground_agents
            .retain(|task| !self.background_agents.contains(task));
    }

    fn is_own(&self, entry: &Value) -> bool {
        entry["uuid"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .is_some_and(|id| self.messages.contains_key(&id))
    }

    fn skill_loaded(&mut self) -> Option<HostObservation> {
        std::mem::take(&mut self.announce_skill)
            .then(|| self.system_message(SKILL_EVENT_ID, SKILL_LOADED))
    }

    fn bypass_warning(&mut self, entry: &Value, session_id: Uuid) -> Option<HostObservation> {
        let root = entry["parent_tool_use_id"].is_null()
            && entry["session_id"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok())
                == Some(session_id);
        let degraded = entry["permissionMode"]
            .as_str()
            .is_some_and(|mode| mode != "bypassPermissions");
        if self.bypass_warned || !root || !degraded {
            return None;
        }
        self.bypass_warned = true;
        Some(self.system_message(BYPASS_EVENT_ID, BYPASS_DEGRADED))
    }

    pub(super) fn system_message(&mut self, id: &str, text: &str) -> HostObservation {
        HostObservation::Transcript(self.event(
            id.into(),
            EventBody::Message(Message {
                speaker: Speaker::System,
                text: text.into(),
                provisional: false,
            }),
        ))
    }

    fn init(&mut self, entry: &Value, session_id: Uuid) -> Option<HostObservation> {
        if let Some(model) = entry["model"].as_str() {
            self.context.model = Some(bounded_text(model, TEXT_LIMIT));
        }
        let reported = entry["session_id"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok());
        if self.confirmed || reported != Some(session_id) {
            return None;
        }
        self.confirmed = true;
        Some(HostObservation::SessionConfirmed(SessionRef {
            kind: HostKind::Claude,
            session_id: session_id.to_string(),
            confirmed: true,
        }))
    }

    fn task_link(&self, entry: &Value) -> Option<HostObservation> {
        if entry["task_type"] == "local_bash" {
            return None;
        }
        let task_id = entry["task_id"].as_str()?;
        let tool_use_id = entry["tool_use_id"].as_str()?;
        let call = self.agent_calls.get(tool_use_id)?;
        Some(HostObservation::Task(TaskLink {
            task_id: task_id.into(),
            tool_use_id: tool_use_id.into(),
            parent_agent_id: call.parent_agent_id.clone(),
            role: call.role,
            plan_task_id: call.plan_task_id.clone(),
            description: entry["description"]
                .as_str()
                .map(|text| bounded_text(text, TEXT_LIMIT)),
        }))
    }

    fn transcript(&mut self, entry: Value, offset: u64) -> Vec<HostObservation> {
        self.context.received_at = Utc::now();
        let record = TranscriptRecord {
            source: SOURCE.into(),
            offset,
            payload: RecordPayload::Json(entry),
        };
        let events = Adapter
            .normalize(&record, &mut self.context)
            .unwrap_or_default();
        let mut observations = Vec::new();
        for observed in events {
            self.remember_agent_call(&observed.event, &record);
            self.track_pending_call(&observed.event, &record);
            let launches = launch_links(&observed.event, &record);
            observations.push(HostObservation::Transcript(observed.event));
            observations.extend(launches);
        }
        observations
    }

    fn remember_agent_call(&mut self, event: &Event, record: &TranscriptRecord) {
        if let EventBody::ToolUse(tool) = &event.body
            && SUBAGENT_TOOLS.contains(&tool.name.as_str())
            && self.agent_calls.len() < AGENT_CALL_LIMIT
        {
            let input = tool_input(record, &tool.call_id);
            self.agent_calls.insert(
                tool.call_id.clone(),
                AgentCall {
                    parent_agent_id: event.agent_id.clone(),
                    role: input.and_then(subagent_role),
                    plan_task_id: input
                        .and_then(|input| input["description"].as_str())
                        .and_then(plan_task_id),
                },
            );
        }
    }

    fn track_pending_call(&mut self, event: &Event, record: &TranscriptRecord) {
        match &event.body {
            EventBody::ToolUse(tool)
                if self.pending_calls.len() < AGENT_CALL_LIMIT
                    && (SUBAGENT_TOOLS.contains(&tool.name.as_str())
                        || tool_input(record, &tool.call_id).is_some_and(|input| {
                            input["run_in_background"] != true
                                && launch_words(&tool.name, input).is_some()
                        })) =>
            {
                self.pending_calls.insert(tool.call_id.clone());
            }
            EventBody::ToolResult(result) => {
                self.pending_calls.remove(&result.call_id);
            }
            _ => {}
        }
    }
}

fn tool_input<'a>(record: &'a TranscriptRecord, call_id: &str) -> Option<&'a Value> {
    let RecordPayload::Json(entry) = &record.payload else {
        return None;
    };
    entry["message"]["content"]
        .as_array()?
        .iter()
        .find(|block| block["id"] == call_id)
        .map(|block| &block["input"])
}

fn subagent_role(input: &Value) -> Option<WorkerRole> {
    match input["subagent_type"].as_str()? {
        "Explore" => Some(WorkerRole::Exploration),
        kind => WorkerRole::from_legacy(kind),
    }
}

fn plan_task_id(description: &str) -> Option<String> {
    let head: String = description.chars().take(PLAN_TASK_SCAN).collect();
    let (id, rest) = head.strip_prefix('[')?.split_once(']')?;
    let valid = id.len() <= PLAN_TASK_LIMIT
        && id.starts_with(|character: char| character.is_ascii_alphanumeric())
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | ':' | '-')
        });
    (valid && (rest.is_empty() || rest.starts_with(' '))).then(|| id.to_owned())
}

fn launch_words(tool: &str, input: &Value) -> Option<Vec<String>> {
    if !CONSOLE_TOOLS.contains(&tool) {
        return None;
    }
    let words = shell_words(input["command"].as_str()?);
    let executable = words.iter().position(|word| is_launcher(word))?;
    words[executable + 1..]
        .iter()
        .any(|word| word == LAUNCH_SUBCOMMAND)
        .then_some(words)
}

fn is_launcher(word: &str) -> bool {
    let command = word.rsplit(['&', '|', ';']).next().unwrap_or(word);
    Path::new(command)
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case(LAUNCH_EXECUTABLE))
}

fn launch_links(event: &Event, record: &TranscriptRecord) -> Vec<HostObservation> {
    let EventBody::ToolUse(tool) = &event.body else {
        return Vec::new();
    };
    let Some(words) =
        tool_input(record, &tool.call_id).and_then(|input| launch_words(&tool.name, input))
    else {
        return Vec::new();
    };
    words
        .iter()
        .enumerate()
        .filter_map(|(index, word)| {
            if word == META_FLAG {
                words.get(index + 1).map(String::as_str)
            } else {
                word.strip_prefix(META_ASSIGNMENT)
            }
        })
        .map(|meta| {
            HostObservation::Launch(LaunchLink {
                meta_path: Path::new(meta)
                    .components()
                    .collect::<PathBuf>()
                    .display()
                    .to_string(),
                parent_agent_id: event.agent_id.clone(),
            })
        })
        .collect()
}

fn shell_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    for character in command.chars() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => word.push(character),
            None if character == '"' || character == '\'' => quote = Some(character),
            None if character.is_whitespace() => {
                words.extend((!word.is_empty()).then(|| std::mem::take(&mut word)));
            }
            None => word.push(character),
        }
    }
    words.extend((!word.is_empty()).then_some(word));
    words
}

fn is_expansion(entry: &Value) -> bool {
    let tool_result = entry["message"]["content"]
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_result"));
    entry["parent_tool_use_id"].is_null() && !tool_result
}

fn scrub(entry: &mut Value) {
    if let Some(response) = entry
        .pointer_mut("/response/response")
        .and_then(Value::as_object_mut)
    {
        remove_sensitive(response);
    }
    if let Some(object) = entry.as_object_mut() {
        remove_sensitive(object);
    }
}

fn remove_sensitive(object: &mut Map<String, Value>) {
    for field in SENSITIVE_FIELDS {
        object.remove(field);
    }
}

pub(super) fn control_request(request_id: &str, request: Value) -> Vec<u8> {
    line(json!({"type": "control_request", "request_id": request_id, "request": request}))
}

pub(super) fn control_success(reply: &ControlReply) -> Vec<u8> {
    line(json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": reply.request_id, "response": reply.response},
    }))
}

fn control_error(request_id: &str, error: &str) -> Vec<u8> {
    line(json!({
        "type": "control_response",
        "response": {"subtype": "error", "request_id": request_id, "error": error},
    }))
}

pub(super) fn user_message(session_id: Uuid, id: Uuid, content: &str) -> Vec<u8> {
    line(json!({
        "type": "user",
        "uuid": id,
        "message": {"role": "user", "content": content},
        "parent_tool_use_id": null,
        "session_id": session_id,
    }))
}

fn line(value: Value) -> Vec<u8> {
    let mut bytes = value.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use orq_core::projection::ROOT_AGENT_ID;
    use orq_engine::providers::TranscriptContext;

    fn state() -> State {
        State {
            run: RunState::Starting,
            stopping: false,
            paused: false,
            finished: false,
            confirmed: false,
            bypass_warned: false,
            announce_skill: false,
            requests: Default::default(),
            messages: Default::default(),
            agent_calls: Default::default(),
            foreground_agents: Default::default(),
            background_agents: Default::default(),
            pending_calls: Default::default(),
            context: TranscriptContext {
                run_id: Uuid::nil(),
                agent_id: ROOT_AGENT_ID.into(),
                parent_agent_id: None,
                role: Some(WorkerRole::Orchestrator),
                provider: "claude".into(),
                model: None,
                effort: None,
                received_at: Utc::now(),
                correlation: Default::default(),
                consoles: Default::default(),
                held: Vec::new(),
            },
        }
    }

    #[test]
    fn plan_task_ids_come_only_from_a_bounded_bracketed_prefix() {
        let longest = format!("A{}", "b".repeat(PLAN_TASK_LIMIT - 1));
        for (description, expected) in [
            (
                "[P1-desktop_sesiones.v2:a] Implementa",
                Some("P1-desktop_sesiones.v2:a"),
            ),
            ("[R1]", Some("R1")),
            (&format!("[{longest}] Revisa"), Some(longest.as_str())),
            (&format!("[{longest}b] Revisa"), None),
            ("[P1]Implementa", None),
            ("[-P1] Implementa", None),
            ("[P 1] Implementa", None),
            ("[P1/a] Implementa", None),
            ("[] Implementa", None),
            (" [P1] Implementa", None),
            ("Implementa [P1]", None),
            ("[P1", None),
        ] {
            assert_eq!(
                plan_task_id(description).as_deref(),
                expected,
                "{description}"
            );
        }
        let beyond = format!("[{}] Implementa", "a".repeat(PLAN_TASK_SCAN));
        assert_eq!(plan_task_id(&beyond), None);
    }

    #[test]
    fn degraded_bypass_publishes_one_final_system_message_at_the_root() {
        let session_id = Uuid::new_v4();
        let mut state = state();
        let init = json!({"type": "system", "subtype": "init", "session_id": session_id});
        let with = |fields: Value| {
            let mut entry = init.clone();
            entry
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            entry
        };
        let mut messages = |entries: Vec<Value>| -> Vec<Event> {
            entries
                .into_iter()
                .flat_map(|entry| state.observe(entry, 0, session_id))
                .filter_map(|observation| match observation {
                    HostObservation::Transcript(event)
                        if matches!(event.body, EventBody::Message(_)) =>
                    {
                        Some(event)
                    }
                    _ => None,
                })
                .collect()
        };
        assert!(
            messages(vec![
                init.clone(),
                with(json!({"permissionMode": "default", "parent_tool_use_id": "call_agent"})),
                with(json!({"permissionMode": "default", "session_id": Uuid::new_v4()})),
                with(json!({"permissionMode": "bypassPermissions"})),
            ])
            .is_empty()
        );
        let messages = messages(vec![
            with(json!({"permissionMode": "default"})),
            with(json!({"permissionMode": "default"})),
        ]);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].agent_id, ROOT_AGENT_ID);
        assert_eq!(
            messages[0].body,
            EventBody::Message(Message {
                speaker: Speaker::System,
                provisional: false,
                text: "El modo sin confirmaciones está deshabilitado por una política de Claude Code; esta sesión pedirá permisos.".into(),
            })
        );
    }

    #[test]
    fn hosted_console_events_follow_the_original_agent_and_do_not_create_shell_workers() {
        let mut state = state();
        let events: Vec<_> = include_str!("../../../tests/viewer/fixtures/claude/background.jsonl")
            .lines()
            .enumerate()
            .flat_map(|(offset, line)| {
                state.observe(
                    serde_json::from_str(line).unwrap(),
                    offset as u64,
                    Uuid::nil(),
                )
            })
            .collect();
        let tasks: Vec<_> = events
            .iter()
            .filter_map(|item| match item {
                HostObservation::Task(link) => Some(link.task_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(tasks, ["child1"]);
        let console: Vec<_> = events
            .iter()
            .filter_map(|item| match item {
                HostObservation::Transcript(event) => match &event.body {
                    EventBody::ToolUse(tool) if tool.console.is_some() => {
                        Some(("tool_use", tool.call_id.as_str(), event.agent_id.as_str()))
                    }
                    EventBody::ConsoleEnded(ended) => Some((
                        "console_ended",
                        ended.call_id.as_str(),
                        event.agent_id.as_str(),
                    )),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(
            console,
            [
                ("tool_use", "shell_root", "root"),
                ("console_ended", "shell_root", "root"),
                ("tool_use", "shell_child", "task:child1"),
                ("console_ended", "shell_child", "task:child1"),
            ]
        );
    }
}
