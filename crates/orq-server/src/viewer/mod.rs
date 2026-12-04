mod handoff;
mod projection;
mod tail;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::Utc;
use orq_core::event::Event;
use orq_core::projection::{ROOT_AGENT_ID, RunEventFrame, WorkerRole, task_agent_id};
use orq_engine::providers::{
    ProviderAdapter, ProviderIo, Registry, TranscriptContext, TranscriptLocation, TranscriptSource,
};
use orq_engine::store::app::{AppStore, AppStoreError};
use orq_engine::supervisor::worker::LaunchRecord;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

use crate::host::{HostObservation, LaunchLink, TaskLink};
use handoff::{Plan, Watched, record_files};
use projection::{Projection, is_terminal};
use tail::Tail;

const POLL: Duration = Duration::from_millis(400);
const SOURCE_REFRESH: Duration = Duration::from_secs(4);
const QUEUE: usize = 1024;
const LINK_LIMIT: usize = 4096;

#[derive(Clone)]
pub struct Timeline {
    run_id: Uuid,
    store: Arc<Mutex<AppStore>>,
    frames: broadcast::Sender<RunEventFrame>,
}

impl Timeline {
    pub fn new(run_id: Uuid, store: Arc<Mutex<AppStore>>) -> Self {
        Self {
            run_id,
            store,
            frames: broadcast::channel(QUEUE).0,
        }
    }

    pub fn run_id(&self) -> Uuid {
        self.run_id
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RunEventFrame> {
        self.frames.subscribe()
    }

    pub fn replay(&self) -> Result<Vec<RunEventFrame>, AppStoreError> {
        self.store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replay(self.run_id)
    }

    pub fn publish(
        &self,
        write: impl FnOnce(&mut AppStore, Uuid) -> Result<Vec<RunEventFrame>, AppStoreError>,
    ) -> Result<Vec<RunEventFrame>, AppStoreError> {
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        let frames = write(&mut store, self.run_id)?;
        for frame in &frames {
            let _ = self.frames.send(frame.clone());
        }
        Ok(frames)
    }
}

pub struct ViewerStart {
    pub timeline: Timeline,
    pub run_dir: PathBuf,
    pub registry: Registry<'static>,
    pub io: ProviderIo,
}

pub struct ViewerHandle {
    commands: Option<mpsc::Sender<HostObservation>>,
    thread: Option<JoinHandle<()>>,
}

pub fn start(request: ViewerStart) -> Result<ViewerHandle, AppStoreError> {
    let viewer = Viewer {
        run_id: request.timeline.run_id(),
        projection: Projection::load(request.timeline)?,
        run_dir: request.run_dir,
        registry: request.registry,
        io: request.io,
        plan: Plan::default(),
        plan_file: Watched::default(),
        records: HashMap::new(),
        followers: HashMap::new(),
        launch_parents: HashMap::new(),
        native_tasks: HashMap::new(),
    };
    let (commands, receiver) = mpsc::channel(QUEUE);
    Ok(ViewerHandle {
        commands: Some(commands),
        thread: Some(thread::spawn(move || viewer.run(receiver))),
    })
}

impl ViewerHandle {
    pub async fn observe(&self, observation: &HostObservation) {
        let relevant = matches!(
            observation,
            HostObservation::Transcript(_)
                | HostObservation::Task(_)
                | HostObservation::Launch(_)
                | HostObservation::State(_)
        );
        let (Some(commands), Some(thread)) = (&self.commands, &self.thread) else {
            return;
        };
        if relevant && commands.send(observation.clone()).await.is_ok() {
            thread.thread().unpark();
        }
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.commands.take();
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

impl Drop for ViewerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Viewer {
    run_id: Uuid,
    run_dir: PathBuf,
    registry: Registry<'static>,
    io: ProviderIo,
    projection: Projection,
    plan: Plan,
    plan_file: Watched,
    records: HashMap<Uuid, Watched>,
    followers: HashMap<Uuid, Follower>,
    launch_parents: HashMap<String, Option<String>>,
    native_tasks: HashMap<String, (String, Option<WorkerRole>)>,
}

impl Viewer {
    fn run(mut self, mut commands: mpsc::Receiver<HostObservation>) {
        let mut next_tick = Instant::now();
        loop {
            loop {
                match commands.try_recv() {
                    Ok(observation) => self.observe(observation),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.tick();
                        return;
                    }
                }
            }
            if Instant::now() >= next_tick {
                self.tick();
                next_tick = Instant::now() + POLL;
            }
            thread::park_timeout(next_tick.saturating_duration_since(Instant::now()));
        }
    }

    fn observe(&mut self, observation: HostObservation) {
        match observation {
            HostObservation::Transcript(event) => self.projection.events(vec![event]),
            HostObservation::Task(link) => self.link_task(link),
            HostObservation::Launch(link) => self.link_launch(link),
            HostObservation::State(state) => self.projection.host_state(state),
            _ => {}
        }
    }

    fn link_task(&mut self, link: TaskLink) {
        let assignment = handoff::assignment(link.plan_task_id.as_deref(), link.role, &self.plan);
        let id = task_agent_id(&link.task_id);
        if let Some(plan_task_id) = &link.plan_task_id
            && (self.native_tasks.len() < LINK_LIMIT || self.native_tasks.contains_key(&id))
        {
            self.native_tasks
                .insert(id, (plan_task_id.clone(), link.role));
        }
        self.projection.task(link, assignment);
    }

    fn link_launch(&mut self, link: LaunchLink) {
        if self.launch_parents.len() >= LINK_LIMIT
            && !self.launch_parents.contains_key(&link.meta_path)
        {
            return;
        }
        self.launch_parents
            .entry(link.meta_path)
            .and_modify(|parent| {
                if parent.as_ref() != Some(&link.parent_agent_id) {
                    *parent = None;
                }
            })
            .or_insert(Some(link.parent_agent_id));
    }

    fn tick(&mut self) {
        if let Some(plan) = self.plan_file.changed(&self.run_dir.join("plan.json")) {
            self.plan = plan;
            for follower in self.followers.values() {
                self.projection.worker(handoff::worker(
                    &follower.record,
                    &follower.parent,
                    &self.plan,
                ));
            }
            for (id, (plan_task_id, fallback)) in &self.native_tasks {
                let assignment = handoff::assignment(Some(plan_task_id), *fallback, &self.plan);
                self.projection.assign(id, assignment);
            }
        }
        for (launch_id, path) in record_files(&self.run_dir.join("workers")) {
            if let Some(record) = self
                .records
                .entry(launch_id)
                .or_default()
                .changed::<LaunchRecord>(&path)
                .filter(|record| record.launch_id == launch_id)
            {
                self.launch(record);
            }
        }
        for follower in self.followers.values_mut() {
            let events = follower.poll(self.run_id, &self.io);
            self.projection.events(events);
        }
    }

    fn launch(&mut self, record: LaunchRecord) {
        let (run_id, registry) = (self.run_id, self.registry);
        let launch_parents = &self.launch_parents;
        let follower = self.followers.entry(record.launch_id).or_insert_with(|| {
            let parent = launch_parents
                .get(&record.meta_path)
                .cloned()
                .flatten()
                .unwrap_or_else(|| ROOT_AGENT_ID.into());
            Follower {
                adapter: registry.find_or_generic(&record.integration),
                context: handoff::context(&record, &parent, run_id),
                record: record.clone(),
                parent,
                tails: Vec::new(),
                seen: HashSet::new(),
                refreshed: None,
            }
        });
        self.projection
            .worker(handoff::worker(&record, &follower.parent, &self.plan));
        follower.record = record;
        follower.refreshed = None;
    }
}

struct Follower {
    adapter: &'static dyn ProviderAdapter,
    record: LaunchRecord,
    parent: String,
    context: TranscriptContext,
    tails: Vec<Tail>,
    seen: HashSet<String>,
    refreshed: Option<Instant>,
}

impl Follower {
    fn poll(&mut self, run_id: Uuid, io: &ProviderIo) -> Vec<Event> {
        let due = self.refreshed.is_none_or(|refreshed| {
            !is_terminal(self.record.state) && refreshed.elapsed() >= SOURCE_REFRESH
        });
        if due {
            self.refresh(run_id, io);
        }
        self.context.received_at = Utc::now();
        let mut events = Vec::new();
        for tail in &mut self.tails {
            for record in tail.poll() {
                let observed = self
                    .adapter
                    .normalize(&record, &mut self.context)
                    .unwrap_or_default();
                for item in observed {
                    if self.seen.insert(item.dedup_key) {
                        let mut event = item.event;
                        event.id = format!("{}/{}", self.context.agent_id, event.id);
                        events.push(event);
                    }
                }
            }
        }
        events
    }

    fn refresh(&mut self, run_id: Uuid, io: &ProviderIo) {
        self.refreshed = Some(Instant::now());
        let Ok(mut sources) = self
            .adapter
            .transcript_sources(&handoff::observed_run(&self.record, run_id), io)
        else {
            return;
        };
        sources.retain(|source| !matches!(source.location, TranscriptLocation::VendorLookup(_)));
        sources.sort_by_key(|source| source.priority);
        let mut previous = std::mem::take(&mut self.tails);
        self.tails = sources
            .into_iter()
            .map(
                |TranscriptSource {
                     identity, location, ..
                 }| {
                    let path = location.path().to_path_buf();
                    match previous
                        .iter()
                        .position(|tail| tail.identity == identity && tail.path == path)
                    {
                        Some(index) => previous.swap_remove(index),
                        None => Tail::new(identity, path),
                    }
                },
            )
            .collect();
    }
}
