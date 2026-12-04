use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::Utc;
use orq_core::event::{Event, EventBody, Message, Speaker, TEXT_LIMIT};
use orq_core::projection::{
    ClosedInteraction, InteractionOutcome, ROOT_AGENT_ID, RunState, WorkerRole,
};
use orq_core::secrets::bounded_text;
use orq_engine::providers::claude::Adapter;
use orq_engine::providers::{ProviderAdapter, TranscriptContext};
use orq_engine::supervisor::process::{CommandSpec, OwnedChild, spawn_piped};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::Launch;
use super::stream::{self, AgentCall};
use crate::host::{
    HostError, HostFuture, HostKind, HostObservation, HostSession, HostStart, HostedSession,
    InteractionAnswer, InteractionBroker, InteractionId, MessageReceipt, SessionRef, UserMessage,
};

const MESSAGE_QUEUE: usize = 32;
const CONTROL_QUEUE: usize = 64;
const OBSERVATION_QUEUE: usize = 1024;
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(60);
const STOP_GRACE: Duration = Duration::from_secs(5);
const MINIMUM_VERSION: &str = "2.1.334";
const SKILL: &str = "orquestador";
pub(super) const PAUSE_HOOK: &str = "orq_pause";
pub(super) const PAUSE_REASON: &str = "Orquestador en pausa: no ejecutes herramientas ni lances trabajadores hasta que el usuario lo reanude.";
const PAUSED: &str = "Orquestador en pausa.";
const RESUMED: &str = "Orquestador reanudado.";
const RESUME_MESSAGE: &str = "Reanudado por el usuario: continúa donde lo dejaste.";

pub(super) struct Shared {
    pub(super) session_id: Uuid,
    observations: mpsc::Sender<HostObservation>,
    control: mpsc::Sender<Outgoing>,
    messages: mpsc::Sender<Vec<u8>>,
    state: Mutex<State>,
    broker: Mutex<Box<dyn InteractionBroker>>,
    pub(super) results: watch::Sender<u64>,
    exited: watch::Sender<bool>,
    kill: Mutex<Option<oneshot::Sender<()>>>,
}

pub(super) struct State {
    pub(super) run: RunState,
    pub(super) stopping: bool,
    pub(super) paused: bool,
    pub(super) finished: bool,
    pub(super) confirmed: bool,
    pub(super) bypass_warned: bool,
    pub(super) announce_skill: bool,
    pub(super) requests: HashMap<String, oneshot::Sender<Option<Value>>>,
    pub(super) messages: HashMap<Uuid, String>,
    pub(super) agent_calls: HashMap<String, AgentCall>,
    pub(super) foreground_agents: HashSet<String>,
    pub(super) background_agents: HashSet<String>,
    pub(super) pending_calls: HashSet<String>,
    pub(super) context: TranscriptContext,
}

enum Outgoing {
    Line(Vec<u8>),
    Close,
}

#[derive(Deserialize)]
struct Initialized {
    #[serde(default)]
    commands: Vec<SlashCommand>,
    claude_code_version: Option<String>,
}

#[derive(Deserialize)]
struct SlashCommand {
    name: String,
}

struct ClaudeSession(Arc<Shared>);

pub(super) async fn open(
    spec: &CommandSpec,
    request: HostStart,
    launch: Launch,
    broker: Box<dyn InteractionBroker>,
) -> Result<HostedSession, HostError> {
    let mut child = spawn_piped(spec)
        .map_err(|_| HostError::Unavailable("No se pudo iniciar Claude Code.".into()))?;
    let (Some(stdin), Some(stdout), Some(mut stderr)) = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
    ) else {
        return Err(HostError::Unavailable(
            "No se pudo conectar con Claude Code.".into(),
        ));
    };
    let (observations, receiver) = mpsc::channel(OBSERVATION_QUEUE);
    let (control, control_queue) = mpsc::channel(CONTROL_QUEUE);
    let (messages, message_queue) = mpsc::channel(MESSAGE_QUEUE);
    let (kill, killed) = oneshot::channel();
    let shared = Arc::new(Shared {
        session_id: launch.session_id(),
        observations,
        control,
        messages,
        state: Mutex::new(State {
            run: RunState::Starting,
            stopping: false,
            paused: false,
            finished: false,
            confirmed: false,
            bypass_warned: false,
            announce_skill: matches!(launch, Launch::New(_)),
            requests: HashMap::new(),
            messages: HashMap::new(),
            agent_calls: HashMap::new(),
            foreground_agents: HashSet::new(),
            background_agents: HashSet::new(),
            pending_calls: HashSet::new(),
            context: root_context(request.run_id),
        }),
        broker: Mutex::new(broker),
        results: watch::Sender::new(0),
        exited: watch::Sender::new(false),
        kill: Mutex::new(Some(kill)),
    });
    tokio::spawn(write(stdin, control_queue, message_queue));
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    });
    let reader = tokio::spawn(stream::read(stdout, Arc::clone(&shared)));
    tokio::spawn(supervise(child, killed, reader, Arc::clone(&shared)));
    let session = ClaudeSession(shared);
    session.0.initialize().await?;
    let content = match launch {
        Launch::New(_) => skill_command(&request.prompt),
        Launch::Resume(_) => request.prompt.clone(),
    };
    let first = UserMessage {
        id: Uuid::new_v4(),
        text: request.prompt,
    };
    session.0.send_user(first, content).await?;
    Ok(HostedSession {
        id: SessionRef {
            kind: HostKind::Claude,
            session_id: launch.session_id().to_string(),
            confirmed: false,
        },
        handle: Box::new(session),
        observations: receiver,
    })
}

impl HostSession for ClaudeSession {
    fn send_user_message(&self, message: UserMessage) -> HostFuture<MessageReceipt> {
        let shared = Arc::clone(&self.0);
        Box::pin(async move {
            let content = message.text.clone();
            shared.send_user(message, content).await
        })
    }

    fn answer(&self, interaction: InteractionId, answer: InteractionAnswer) -> HostFuture<()> {
        let shared = Arc::clone(&self.0);
        Box::pin(async move { shared.answer(interaction, answer).await })
    }

    fn stop(&self) -> HostFuture<()> {
        let shared = Arc::clone(&self.0);
        Box::pin(async move { shared.stop().await })
    }

    fn pause(&self) -> HostFuture<()> {
        let shared = Arc::clone(&self.0);
        Box::pin(async move { shared.pause().await })
    }

    fn resume(&self) -> HostFuture<()> {
        let shared = Arc::clone(&self.0);
        Box::pin(async move { shared.resume().await })
    }
}

impl Drop for ClaudeSession {
    fn drop(&mut self) {
        self.0.kill();
    }
}

impl Shared {
    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn broker(&self) -> MutexGuard<'_, Box<dyn InteractionBroker>> {
        self.broker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) async fn observe(&self, observation: HostObservation) {
        let _ = self.observations.send(observation).await;
    }

    pub(super) async fn send_control(&self, line: Vec<u8>) -> Result<(), HostError> {
        self.control
            .send(Outgoing::Line(line))
            .await
            .map_err(|_| HostError::Inactive)
    }

    fn kill(&self) {
        let kill = self
            .kill
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(kill) = kill {
            let _ = kill.send(());
        }
    }

    async fn initialize(&self) -> Result<(), HostError> {
        let response = tokio::time::timeout(
            INITIALIZE_TIMEOUT,
            self.request(json!({
                "subtype": "initialize",
                "hooks": {"PreToolUse": [{"matcher": null, "hookCallbackIds": [PAUSE_HOOK]}]},
            })),
        )
        .await
        .map_err(|_| {
            HostError::Unavailable("Claude Code no respondió a la inicialización.".into())
        })??;
        let initialized: Initialized = serde_json::from_value(response).map_err(|_| {
            HostError::Protocol("Claude Code devolvió una inicialización no válida.".into())
        })?;
        if !initialized
            .claude_code_version
            .as_deref()
            .is_some_and(supported_version)
        {
            return Err(HostError::Unavailable(format!(
                "Se necesita Claude Code {MINIMUM_VERSION} o posterior."
            )));
        }
        if !initialized
            .commands
            .iter()
            .any(|command| command.name == SKILL)
        {
            return Err(HostError::Unavailable(format!(
                "La skill {SKILL} no está disponible en Claude Code."
            )));
        }
        Ok(())
    }

    async fn request(&self, request: Value) -> Result<Value, HostError> {
        let id = request_id();
        let (sender, receiver) = oneshot::channel();
        self.state().requests.insert(id.clone(), sender);
        self.send_control(stream::control_request(&id, request))
            .await?;
        receiver.await.ok().flatten().ok_or_else(|| {
            HostError::Protocol("Claude Code rechazó la solicitud de control.".into())
        })
    }

    async fn send_user(
        &self,
        message: UserMessage,
        content: String,
    ) -> Result<MessageReceipt, HostError> {
        let receipt = MessageReceipt {
            message_id: message.id,
        };
        let slot = self.observations.reserve().await.ok();
        let mut state = self.state();
        state.accepts_input()?;
        match state.messages.get(&message.id) {
            Some(text) if *text == message.text => return Ok(receipt),
            Some(_) => return Err(HostError::MessageConflict),
            None => {}
        }
        self.messages
            .try_send(stream::user_message(self.session_id, message.id, &content))
            .map_err(queue_error)?;
        let bubble = state.event(
            message.id.to_string(),
            EventBody::Message(Message {
                speaker: Speaker::User,
                text: bounded_text(&message.text, TEXT_LIMIT),
                provisional: false,
            }),
        );
        state.messages.insert(message.id, message.text);
        if let Some(slot) = slot {
            slot.send(HostObservation::Transcript(bubble));
        }
        Ok(receipt)
    }

    async fn answer(
        &self,
        interaction: InteractionId,
        answer: InteractionAnswer,
    ) -> Result<(), HostError> {
        let control = self
            .control
            .reserve()
            .await
            .map_err(|_| HostError::Inactive)?;
        let slot = self.observations.reserve().await.ok();
        self.state().accepts_input()?;
        let mut broker = self.broker();
        let reply = broker.answer(interaction, answer)?;
        control.send(Outgoing::Line(stream::control_success(&reply)));
        drop(broker);
        if let Some(slot) = slot {
            slot.send(HostObservation::InteractionClosed(ClosedInteraction {
                id: interaction,
                outcome: InteractionOutcome::Answered,
            }));
        }
        Ok(())
    }

    async fn stop(&self) -> Result<(), HostError> {
        let interrupt = {
            let mut state = self.state();
            if state.finished {
                return Err(HostError::Inactive);
            }
            if state.stopping {
                return Ok(());
            }
            state.stopping = true;
            state.run != RunState::Idle
        };
        self.observe(HostObservation::State(RunState::Stopping))
            .await;
        self.close_interactions().await;
        if interrupt {
            let mut results = self.results.subscribe();
            if self.send_control(interrupt_request()).await.is_ok() {
                let _ = tokio::time::timeout(STOP_GRACE, results.changed()).await;
            }
        }
        let _ = self.control.send(Outgoing::Close).await;
        if !self.wait_exit().await {
            self.kill();
            self.wait_exit().await;
        }
        Ok(())
    }

    async fn pause(&self) -> Result<(), HostError> {
        let notice = {
            let mut state = self.state();
            if state.stopping || state.finished {
                return Err(HostError::Inactive);
            }
            if state.paused {
                return Ok(());
            }
            state.paused = true;
            state.system_message(&notice_id(), PAUSED)
        };
        self.observe(notice).await;
        let withdrawn = self.broker().withdraw_all(PAUSE_REASON);
        for (closed, reply) in withdrawn {
            self.send_control(stream::control_success(&reply)).await?;
            self.observe(HostObservation::InteractionClosed(closed))
                .await;
        }
        let state = self.state();
        if state.paused && state.run != RunState::Idle && !state.is_working() {
            let queued = self.control.try_send(Outgoing::Line(interrupt_request()));
            if let Err(mpsc::error::TrySendError::Closed(_)) = queued {
                return Err(HostError::Inactive);
            }
        }
        Ok(())
    }

    async fn resume(&self) -> Result<(), HostError> {
        let id = Uuid::new_v4();
        let notice = {
            let mut state = self.state();
            if state.stopping || state.finished {
                return Err(HostError::Inactive);
            }
            if !state.paused {
                return Err(HostError::NotPaused);
            }
            self.messages
                .try_send(stream::user_message(self.session_id, id, RESUME_MESSAGE))
                .map_err(queue_error)?;
            state.paused = false;
            state.messages.insert(id, RESUME_MESSAGE.into());
            state.system_message(&notice_id(), RESUMED)
        };
        self.observe(notice).await;
        Ok(())
    }

    async fn wait_exit(&self) -> bool {
        let mut exited = self.exited.subscribe();
        tokio::time::timeout(STOP_GRACE, exited.wait_for(|done| *done))
            .await
            .is_ok_and(|done| done.is_ok())
    }

    async fn close_interactions(&self) {
        let closed = self.broker().close_all();
        for interaction in closed {
            self.observe(HostObservation::InteractionClosed(interaction))
                .await;
        }
    }

    async fn finish(&self, exit_code: Option<i32>) {
        let last = {
            let mut state = self.state();
            state.finished = true;
            state.requests.clear();
            state.run = if state.stopping {
                RunState::Canceled
            } else if exit_code == Some(0) {
                RunState::Completed
            } else {
                RunState::Interrupted
            };
            state.run
        };
        self.close_interactions().await;
        self.observe(HostObservation::State(last)).await;
        self.observe(HostObservation::Exited { exit_code }).await;
        self.exited.send_replace(true);
    }
}

impl State {
    fn accepts_input(&self) -> Result<(), HostError> {
        if self.stopping || self.finished {
            return Err(HostError::Inactive);
        }
        if self.paused {
            return Err(HostError::Paused);
        }
        Ok(())
    }

    pub(super) fn event(&mut self, id: String, body: EventBody) -> Event {
        self.context.received_at = Utc::now();
        self.context.event(id, None, body)
    }
}

async fn write(
    mut stdin: ChildStdin,
    mut control: mpsc::Receiver<Outgoing>,
    mut messages: mpsc::Receiver<Vec<u8>>,
) {
    loop {
        let outgoing = tokio::select! {
            biased;
            Some(outgoing) = control.recv() => outgoing,
            Some(line) = messages.recv() => Outgoing::Line(line),
            else => return,
        };
        let Outgoing::Line(line) = outgoing else {
            return;
        };
        if stdin.write_all(&line).await.is_err() || stdin.flush().await.is_err() {
            return;
        }
    }
}

async fn supervise(
    mut child: OwnedChild,
    killed: oneshot::Receiver<()>,
    reader: JoinHandle<()>,
    shared: Arc<Shared>,
) {
    let status = tokio::select! {
        status = child.wait() => status.ok(),
        _ = killed => None,
    };
    let status = match status {
        Some(status) => Some(status),
        None => {
            let _ = child.start_kill();
            child.wait().await.ok()
        }
    };
    drop(child);
    let _ = tokio::time::timeout(STOP_GRACE, reader).await;
    let _ = shared.control.try_send(Outgoing::Close);
    shared.finish(status.and_then(|status| status.code())).await;
}

fn root_context(run_id: Uuid) -> TranscriptContext {
    TranscriptContext {
        run_id,
        agent_id: ROOT_AGENT_ID.into(),
        parent_agent_id: None,
        role: Some(WorkerRole::Orchestrator),
        provider: Adapter.descriptor().id.into(),
        model: None,
        effort: None,
        received_at: Utc::now(),
        correlation: HashMap::new(),
        consoles: HashMap::new(),
        held: Vec::new(),
    }
}

fn request_id() -> String {
    format!("req_{}", Uuid::new_v4().simple())
}

fn queue_error<T>(error: mpsc::error::TrySendError<T>) -> HostError {
    match error {
        mpsc::error::TrySendError::Full(_) => HostError::QueueFull,
        mpsc::error::TrySendError::Closed(_) => HostError::Inactive,
    }
}

fn interrupt_request() -> Vec<u8> {
    stream::control_request(&request_id(), json!({"subtype": "interrupt"}))
}

fn notice_id() -> String {
    format!("system:{}", Uuid::new_v4())
}

fn skill_command(prompt: &str) -> String {
    let command = format!("/{SKILL}");
    match prompt.strip_prefix(&command) {
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => prompt.to_owned(),
        _ => format!("{command} {prompt}"),
    }
}

fn supported_version(version: &str) -> bool {
    let numbers = |version: &str| -> Option<Vec<u32>> {
        version
            .split_whitespace()
            .next()?
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    };
    numbers(version).is_some_and(|found| Some(found) >= numbers(MINIMUM_VERSION))
}
