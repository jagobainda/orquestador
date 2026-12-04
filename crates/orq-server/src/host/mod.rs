use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use orq_core::event::Event;
use orq_core::interaction::{Answer, Interaction};
use orq_core::projection::{ClosedInteraction, RunState, WorkerRole};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

pub mod claude;
pub mod interactions;

pub type HostFuture<T> = Pin<Box<dyn Future<Output = Result<T, HostError>> + Send + 'static>>;

pub trait OrchestratorHost: Send + Sync {
    fn start(&self, request: HostStart) -> HostFuture<HostedSession>;
    fn resume_command(&self, session: &SessionRef) -> Option<String>;
}

pub struct HostedSession {
    pub id: SessionRef,
    pub handle: Box<dyn HostSession>,
    pub observations: HostObservationReceiver,
}

pub trait HostSession: Send + Sync {
    fn send_user_message(&self, message: UserMessage) -> HostFuture<MessageReceipt>;
    fn answer(&self, interaction: InteractionId, answer: InteractionAnswer) -> HostFuture<()>;
    fn stop(&self) -> HostFuture<()>;
    fn pause(&self) -> HostFuture<()>;
    fn resume(&self) -> HostFuture<()>;
}

pub trait InteractionBroker: Send {
    fn open(&mut self, request: CanUseToolRequest) -> BrokerDecision;
    fn answer(
        &mut self,
        interaction: InteractionId,
        answer: InteractionAnswer,
    ) -> Result<ControlReply, HostError>;
    fn withdraw(&mut self, request_id: &str) -> Option<ClosedInteraction>;
    fn withdraw_all(&mut self, reason: &str) -> Vec<(ClosedInteraction, ControlReply)>;
    fn close_all(&mut self) -> Vec<ClosedInteraction>;
}

pub type BrokerFactory = Box<dyn Fn() -> Box<dyn InteractionBroker> + Send + Sync>;
pub type HostObservationReceiver = mpsc::Receiver<HostObservation>;
pub type InteractionId = Uuid;
pub type InteractionAnswer = Answer;

#[derive(Debug, Clone, PartialEq)]
pub struct CanUseToolRequest {
    pub request_id: String,
    pub request: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BrokerDecision {
    Open(Interaction),
    Reply(ControlReply),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlReply {
    pub request_id: String,
    pub response: Value,
}

pub struct UnsupportedInteractions;

impl InteractionBroker for UnsupportedInteractions {
    fn open(&mut self, request: CanUseToolRequest) -> BrokerDecision {
        BrokerDecision::Reply(ControlReply {
            request_id: request.request_id,
            response: json!({"behavior": "deny", "message": "La aplicación aún no admite esta interacción."}),
        })
    }

    fn answer(
        &mut self,
        _: InteractionId,
        _: InteractionAnswer,
    ) -> Result<ControlReply, HostError> {
        Err(HostError::StaleInteraction)
    }

    fn withdraw(&mut self, _: &str) -> Option<ClosedInteraction> {
        None
    }

    fn withdraw_all(&mut self, _: &str) -> Vec<(ClosedInteraction, ControlReply)> {
        Vec::new()
    }

    fn close_all(&mut self) -> Vec<ClosedInteraction> {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostStart {
    pub run_id: Uuid,
    pub cwd: PathBuf,
    pub run_dir: PathBuf,
    pub data_dir: PathBuf,
    pub prompt: String,
    pub model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    Claude,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRef {
    pub kind: HostKind,
    pub session_id: String,
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserMessage {
    pub id: Uuid,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageReceipt {
    pub message_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLink {
    pub task_id: String,
    pub tool_use_id: String,
    pub parent_agent_id: String,
    pub role: Option<WorkerRole>,
    pub plan_task_id: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchLink {
    pub meta_path: String,
    pub parent_agent_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HostObservation {
    Transcript(Event),
    Task(TaskLink),
    Launch(LaunchLink),
    State(RunState),
    InteractionOpened(Interaction),
    InteractionClosed(ClosedInteraction),
    SessionConfirmed(SessionRef),
    Exited { exit_code: Option<i32> },
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("La cola del orquestador está llena.")]
    QueueFull,
    #[error("La ejecución no está activa.")]
    Inactive,
    #[error("El orquestador está en pausa. Reanúdalo para continuar.")]
    Paused,
    #[error("El orquestador no está en pausa.")]
    NotPaused,
    #[error("La interacción ya no está pendiente.")]
    StaleInteraction,
    #[error("El mensaje ya se envió con otro texto.")]
    MessageConflict,
    #[error("{0}")]
    InvalidAnswer(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Protocol(String),
}
