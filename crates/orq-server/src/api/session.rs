use std::sync::{Arc, Mutex};

use orq_core::interaction::Interaction;
use orq_core::projection::{
    ClosedInteraction, FramePayload, OpenedInteraction, Run, RunEventFrame, RunState,
};
use orq_engine::store::app::AppStoreError;
use serde::Serialize;
use tokio::sync::{Notify, broadcast};
use uuid::Uuid;

use super::{AppState, Shared, blocking, locked};
use crate::error::ApiError;
use crate::host::{HostObservation, HostSession, HostStart, HostedSession};
use crate::viewer::{Timeline, ViewerHandle};

pub(crate) struct ActiveRun {
    pub(crate) run_id: Uuid,
    pub(super) project_id: Uuid,
    timeline: Timeline,
    live: Mutex<Live>,
    start_canceled: Notify,
}

struct Live {
    state: RunState,
    pending: Vec<Interaction>,
    session: Option<Arc<dyn HostSession>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveRunSummary {
    run_id: Uuid,
    project_id: Uuid,
    state: RunState,
    pending_interactions: usize,
}

enum Change {
    State(RunState),
    Session {
        id: String,
        resume_command: Option<String>,
    },
    Opened(Interaction),
    Closed(ClosedInteraction),
}

impl ActiveRun {
    pub(super) fn new(run: &Run, timeline: Timeline) -> Self {
        Self {
            run_id: run.id,
            project_id: run.project_id,
            timeline,
            live: Mutex::new(Live {
                state: run.state,
                pending: Vec::new(),
                session: None,
            }),
            start_canceled: Notify::new(),
        }
    }

    pub(super) fn summary(&self) -> ActiveRunSummary {
        let live = locked(&self.live);
        ActiveRunSummary {
            run_id: self.run_id,
            project_id: self.project_id,
            state: live.state,
            pending_interactions: live.pending.len(),
        }
    }

    pub(super) fn pending(&self) -> Vec<Interaction> {
        locked(&self.live).pending.clone()
    }

    pub(super) fn session(&self) -> Result<Arc<dyn HostSession>, ApiError> {
        locked(&self.live)
            .session
            .clone()
            .ok_or_else(ApiError::run_inactive)
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<RunEventFrame> {
        self.timeline.subscribe()
    }

    fn apply(&self, change: Change) -> Result<(), AppStoreError> {
        self.timeline
            .publish(|store, run_id| {
                let mut live = locked(&self.live);
                let frames = match change {
                    Change::State(state) => match store.transition(run_id, state) {
                        Err(AppStoreError::InvalidTransition { .. }) => Vec::new(),
                        changed => changed?.into_iter().collect(),
                    },
                    Change::Session { id, resume_command } => store
                        .set_session(run_id, Some(&id), resume_command.as_deref())?
                        .into_iter()
                        .collect(),
                    Change::Opened(interaction) => {
                        let payload = FramePayload::InteractionOpened(OpenedInteraction::Full(
                            interaction.clone(),
                        ));
                        let seq = store.append(run_id, payload.clone())?.seq;
                        live.pending.push(interaction);
                        vec![RunEventFrame { seq, payload }]
                    }
                    Change::Closed(closed) => {
                        let frame =
                            store.append(run_id, FramePayload::InteractionClosed(closed))?;
                        live.pending
                            .retain(|pending| pending.reference().id != closed.id);
                        vec![frame]
                    }
                };
                for frame in &frames {
                    if let FramePayload::RunUpdated(run) = &frame.payload {
                        live.state = run.state;
                    }
                }
                Ok(frames)
            })
            .map(drop)
    }
}

pub(super) async fn request_stop(active: &Arc<ActiveRun>) -> Result<(), ApiError> {
    let run = Arc::clone(active);
    blocking(move || Ok(run.apply(Change::State(RunState::Stopping))?)).await?;
    let session = {
        let live = locked(&active.live);
        if live.state != RunState::Stopping {
            return Err(ApiError::run_inactive());
        }
        live.session.clone()
    };
    match session {
        Some(session) => stop_in_background(session),
        None => active.start_canceled.notify_one(),
    }
    Ok(())
}

pub(super) async fn drive(
    state: Shared,
    active: Arc<ActiveRun>,
    request: HostStart,
    viewer: ViewerHandle,
) {
    let started = tokio::select! {
        biased;
        () = active.start_canceled.notified() => None,
        started = state.host.start(request) => Some(started),
    };
    let ending = match started {
        None => RunState::Canceled,
        Some(Err(error)) => {
            eprintln!("No se pudo iniciar el orquestador: {error}");
            RunState::Failed
        }
        Some(Ok(session)) => follow(&state, &active, &viewer, session).await,
    };
    locked(&active.live).session.take();
    viewer.observe(&HostObservation::State(ending)).await;
    let _ = tokio::task::spawn_blocking(move || viewer.stop()).await;
    locked(&state.active).retain(|entry| entry.run_id != active.run_id);
    record(&active, Change::State(ending)).await;
}

async fn follow(
    state: &AppState,
    active: &Arc<ActiveRun>,
    viewer: &ViewerHandle,
    session: HostedSession,
) -> RunState {
    let HostedSession {
        id,
        handle,
        mut observations,
    } = session;
    let handle: Arc<dyn HostSession> = Arc::from(handle);
    let stopping = {
        let mut live = locked(&active.live);
        live.session = Some(Arc::clone(&handle));
        live.state == RunState::Stopping
    };
    if stopping {
        stop_in_background(handle);
    }
    let assigned = Change::Session {
        id: id.session_id,
        resume_command: None,
    };
    record(active, assigned).await;
    while let Some(observation) = observations.recv().await {
        if let HostObservation::State(state) = observation
            && is_ended(state)
        {
            return state;
        }
        viewer.observe(&observation).await;
        let change = match observation {
            HostObservation::State(state) => Change::State(state),
            HostObservation::InteractionOpened(interaction) => Change::Opened(interaction),
            HostObservation::InteractionClosed(closed) => Change::Closed(closed),
            HostObservation::SessionConfirmed(session) => Change::Session {
                resume_command: state.host.resume_command(&session),
                id: session.session_id,
            },
            HostObservation::Exited { .. } => break,
            HostObservation::Transcript(_)
            | HostObservation::Task(_)
            | HostObservation::Launch(_) => continue,
        };
        record(active, change).await;
    }
    RunState::Interrupted
}

fn is_ended(state: RunState) -> bool {
    matches!(
        state,
        RunState::Completed | RunState::Failed | RunState::Canceled | RunState::Interrupted
    )
}

async fn record(active: &Arc<ActiveRun>, change: Change) {
    let run = Arc::clone(active);
    match tokio::task::spawn_blocking(move || run.apply(change)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => eprintln!("No se pudo registrar un cambio de la ejecución: {error}"),
        Err(error) => eprintln!("No se pudo registrar un cambio de la ejecución: {error}"),
    }
}

fn stop_in_background(session: Arc<dyn HostSession>) {
    tokio::spawn(async move {
        let _ = session.stop().await;
    });
}
