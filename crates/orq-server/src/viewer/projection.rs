use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use chrono::{DateTime, Utc};
use orq_core::event::{Event, EventBody, StatusState};
use orq_core::projection::{
    FramePayload, LAUNCH_AGENT_PREFIX, ROOT_AGENT_ID, RunState, Worker, WorkerState, task_agent_id,
};
use orq_engine::store::app::AppStoreError;
use serde_json::Value;

use super::Timeline;
use super::handoff::{Assignment, elapsed_ms};
use crate::host::TaskLink;

pub(super) struct Projection {
    timeline: Timeline,
    workers: HashMap<String, Worker>,
    events: HashMap<String, u64>,
}

impl Projection {
    pub fn load(timeline: Timeline) -> Result<Self, AppStoreError> {
        let mut workers = HashMap::new();
        let mut events = HashMap::new();
        for frame in timeline.replay()? {
            match frame.payload {
                FramePayload::WorkerUpserted(worker) => {
                    workers.insert(worker.id.clone(), worker);
                }
                FramePayload::TranscriptUpserted(event) => {
                    events.insert(event.id.clone(), fingerprint(&event));
                }
                _ => {}
            }
        }
        Ok(Self {
            timeline,
            workers,
            events,
        })
    }

    pub fn worker(&mut self, worker: Worker) {
        if self.workers.get(&worker.id) != Some(&worker)
            && self.append(FramePayload::WorkerUpserted(worker.clone()))
        {
            self.workers.insert(worker.id.clone(), worker);
        }
    }

    pub fn events(&mut self, events: Vec<Event>) {
        let mut latest: Vec<Event> = Vec::new();
        let mut index = HashMap::new();
        for event in events {
            match index.get(&event.id) {
                Some(&position) => latest[position] = event,
                None => {
                    index.insert(event.id.clone(), latest.len());
                    latest.push(event);
                }
            }
        }
        for event in latest {
            self.event(event);
        }
    }

    pub fn task(&mut self, link: TaskLink, assignment: Assignment) {
        let id = task_agent_id(&link.task_id);
        let provider = self
            .workers
            .get(&link.parent_agent_id)
            .map(|parent| parent.provider.clone())
            .unwrap_or_default();
        let mut worker = self
            .workers
            .get(&id)
            .cloned()
            .unwrap_or_else(|| running(id, provider, Utc::now()));
        worker.parent_id = Some(link.parent_agent_id);
        self.worker(assigned(worker, assignment));
    }

    pub fn assign(&mut self, id: &str, assignment: Assignment) {
        if let Some(worker) = self.workers.get(id).cloned() {
            self.worker(assigned(worker, assignment));
        }
    }

    pub fn host_state(&mut self, state: RunState) {
        let state = match state {
            RunState::Completed => WorkerState::Completed,
            RunState::Failed => WorkerState::Failed,
            RunState::Canceled => WorkerState::Canceled,
            RunState::Interrupted => WorkerState::Unknown,
            _ => return,
        };
        self.settle(ROOT_AGENT_ID, state, Utc::now());
    }

    fn event(&mut self, event: Event) {
        match self.workers.get(&event.agent_id) {
            None => self.worker(Worker {
                parent_id: event.parent_agent_id.clone(),
                role: event.role,
                model: event.model.clone(),
                effort: event.effort.clone(),
                ..running(
                    event.agent_id.clone(),
                    event.provider.clone(),
                    event.timestamp,
                )
            }),
            Some(worker) if worker.model.is_none() && event.model.is_some() => {
                self.worker(Worker {
                    model: event.model.clone(),
                    ..worker.clone()
                });
            }
            Some(_) => {}
        }
        let print = fingerprint(&event);
        if self.events.get(&event.id) != Some(&print)
            && self.append(FramePayload::TranscriptUpserted(event.clone()))
        {
            self.events.insert(event.id.clone(), print);
        }
        if let EventBody::Status(status) = &event.body
            && !event.agent_id.starts_with(LAUNCH_AGENT_PREFIX)
            && let Some(state) = terminal_state(status.state)
        {
            self.settle(&event.agent_id, state, event.timestamp);
        }
    }

    fn settle(&mut self, id: &str, state: WorkerState, at: DateTime<Utc>) {
        let Some(mut worker) = self.workers.get(id).cloned() else {
            return;
        };
        if is_terminal(worker.state) {
            return;
        }
        worker.state = state;
        worker.duration_ms = worker.started_at.map(|started| elapsed_ms(started, at));
        self.worker(worker);
    }

    fn append(&self, payload: FramePayload) -> bool {
        let published = self
            .timeline
            .publish(|store, run_id| Ok(vec![store.append(run_id, payload)?]));
        if let Err(error) = &published {
            eprintln!("No se pudo registrar un evento del visor: {error}");
        }
        published.is_ok()
    }
}

fn assigned(worker: Worker, assignment: Assignment) -> Worker {
    Worker {
        role: assignment.role,
        phase: assignment.phase,
        assigned_files: assignment.files,
        ..worker
    }
}

fn running(id: String, provider: String, started_at: DateTime<Utc>) -> Worker {
    Worker {
        id,
        parent_id: None,
        phase: None,
        role: None,
        provider,
        model: None,
        effort: None,
        selection_reason: None,
        state: WorkerState::Running,
        started_at: Some(started_at),
        duration_ms: None,
        exit_code: None,
        assigned_files: Vec::new(),
        report: None,
    }
}

fn terminal_state(state: StatusState) -> Option<WorkerState> {
    match state {
        StatusState::Completed => Some(WorkerState::Completed),
        StatusState::Failed => Some(WorkerState::Failed),
        StatusState::TimedOut => Some(WorkerState::TimedOut),
        StatusState::Canceled => Some(WorkerState::Canceled),
        _ => None,
    }
}

pub(super) fn is_terminal(state: WorkerState) -> bool {
    matches!(
        state,
        WorkerState::Completed
            | WorkerState::Failed
            | WorkerState::TimedOut
            | WorkerState::Canceled
    )
}

fn fingerprint(event: &Event) -> u64 {
    let mut value = serde_json::to_value(event).unwrap_or_default();
    if let Value::Object(fields) = &mut value {
        fields.remove("receivedAt");
        if fields["timestampSource"] == "received" {
            fields.remove("timestamp");
        }
    }
    let mut hasher = DefaultHasher::new();
    value.to_string().hash(&mut hasher);
    hasher.finish()
}
