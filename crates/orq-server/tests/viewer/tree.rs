use std::fs;

use orq_core::event::{Event, EventBody, Message, Speaker, Status, StatusState, TimestampSource};
use orq_core::projection::{RunState, WorkerRole, WorkerState};
use orq_server::host::{HostObservation, TaskLink};

use super::{Fixture, LAUNCH, STARTED, agent, fixture_lines, uuid};

#[test]
fn nested_tasks_of_a_launched_worker_keep_their_real_parents() {
    let fixture = Fixture::new();
    let _viewer = fixture.start();
    fs::write(
        fixture.stdout(LAUNCH),
        fixture_lines("claude/stdout.jsonl").concat(),
    )
    .unwrap();
    fixture.launch(&fixture.record(LAUNCH, "claude-cli", "claude"));
    let (worker, child, grandchild) = (agent(LAUNCH), "task:hijo1", "task:nieto1");
    let view = fixture.wait("árbol anidado", |view| {
        [child, grandchild].iter().all(|id| {
            view.workers
                .get(*id)
                .is_some_and(|worker| worker.state == WorkerState::Completed)
        })
    });
    assert_eq!(view.parent(&worker), Some("root"));
    assert_eq!(view.parent(child), Some(worker.as_str()));
    assert_eq!(view.parent(grandchild), Some(child));
    assert_eq!(
        view.workers[grandchild].model.as_deref(),
        Some("claude-nieto")
    );
    assert_eq!(view.workers[&worker].state, WorkerState::Running);
    for event in &view.events {
        assert!(view.workers.contains_key(&event.agent_id), "{event:?}");
        assert_eq!(
            view.parent(&event.agent_id),
            event.parent_agent_id.as_deref(),
            "{event:?}"
        );
    }
    view.assert_single_versions();
}

fn host_event(
    fixture: &Fixture,
    id: String,
    agent: &str,
    parent: Option<&str>,
    body: EventBody,
) -> Event {
    let time = STARTED.parse().unwrap();
    Event {
        id,
        run_id: fixture.timeline.run_id(),
        agent_id: agent.into(),
        parent_agent_id: parent.map(str::to_owned),
        role: (agent == "root").then_some(WorkerRole::Orchestrator),
        provider: "claude".into(),
        model: Some("claude-demo".into()),
        effort: None,
        timestamp: time,
        received_at: time,
        timestamp_source: TimestampSource::Provider,
        body,
    }
}

#[tokio::test]
async fn host_observations_build_the_root_tree() {
    let fixture = Fixture::new();
    let viewer = fixture.start();
    let spoken = host_event(
        &fixture,
        uuid(1),
        "root",
        None,
        EventBody::Message(Message {
            speaker: Speaker::Assistant,
            text: "Delego la revisión.".into(),
            provisional: false,
        }),
    );
    let link = |task: &str, parent: &str, role| {
        HostObservation::Task(TaskLink {
            task_id: task.into(),
            tool_use_id: format!("toolu_{task}"),
            parent_agent_id: parent.into(),
            role,
            description: None,
        })
    };
    let finished = host_event(
        &fixture,
        uuid(2),
        "task:anidado",
        Some("task:nativo"),
        EventBody::Status(Status {
            state: StatusState::Completed,
            detail: Some("Hecho".into()),
        }),
    );
    for observation in [
        HostObservation::Transcript(spoken.clone()),
        link("nativo", "root", Some(WorkerRole::Review)),
        link("anidado", "task:nativo", None),
        HostObservation::Transcript(finished),
        HostObservation::Transcript(spoken),
        HostObservation::Exited { exit_code: Some(0) },
        HostObservation::State(RunState::Completed),
    ] {
        viewer.observe(&observation).await;
    }
    let view = fixture.wait("árbol del anfitrión", |view| {
        view.workers
            .get("root")
            .is_some_and(|root| root.state == WorkerState::Completed)
    });
    let root = &view.workers["root"];
    assert_eq!(
        (
            root.parent_id.as_deref(),
            root.role,
            root.provider.as_str(),
            root.model.as_deref()
        ),
        (
            None,
            Some(WorkerRole::Orchestrator),
            "claude",
            Some("claude-demo")
        )
    );
    let native = &view.workers["task:nativo"];
    assert_eq!(
        (
            native.parent_id.as_deref(),
            native.role,
            native.provider.as_str()
        ),
        (Some("root"), Some(WorkerRole::Review), "claude")
    );
    assert_eq!(view.parent("task:anidado"), Some("task:nativo"));
    assert_eq!(view.workers["task:anidado"].state, WorkerState::Completed);
    assert_eq!(view.workers["task:nativo"].state, WorkerState::Running);
    assert_eq!(view.events.len(), 2);
    assert!(view.event(&uuid(1)).is_some());
    view.assert_single_versions();
}
