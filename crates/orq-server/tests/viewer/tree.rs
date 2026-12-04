use std::fs;
use std::thread;

use orq_core::event::{Event, EventBody, Message, Speaker, Status, StatusState, TimestampSource};
use orq_core::projection::{RunState, WorkerRole, WorkerState};
use orq_server::host::{HostObservation, LaunchLink, TaskLink};
use serde_json::{Value, json};

use super::{Fixture, LAUNCH, SETTLE, STARTED, View, agent, fixture_lines, uuid, write_atomic};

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
            plan_task_id: None,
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

#[tokio::test]
async fn a_launch_hangs_from_the_agent_that_ran_it_only_with_a_unique_link() {
    let fixture = Fixture::new();
    let viewer = fixture.start();
    let (linked, ambiguous, unlinked) = (
        LAUNCH,
        "77777777-7777-4777-8777-777777777777",
        "88888888-8888-4888-8888-888888888888",
    );
    let record = |launch: &str| fixture.record(launch, "desconocida", "ejemplo");
    let link = |launch: &str, parent: &str| {
        HostObservation::Launch(LaunchLink {
            meta_path: record(launch)["metaPath"].as_str().unwrap().into(),
            parent_agent_id: parent.into(),
        })
    };
    for observation in [
        link(linked, "task:sub"),
        link(linked, "task:sub"),
        link(ambiguous, "task:sub"),
        link(ambiguous, "root"),
        HostObservation::Task(TaskLink {
            task_id: "sub".into(),
            tool_use_id: "toolu_sub".into(),
            parent_agent_id: "root".into(),
            role: Some(WorkerRole::Implementation),
            plan_task_id: None,
            description: None,
        }),
    ] {
        viewer.observe(&observation).await;
    }
    fixture.wait("subagente", |view| view.workers.contains_key("task:sub"));
    for launch in [linked, ambiguous, unlinked] {
        fs::write(fixture.stdout(launch), b"hola\n").unwrap();
        fixture.launch(&record(launch));
    }
    let view = fixture.wait("tres lanzamientos con salida", |view| {
        [linked, ambiguous, unlinked]
            .iter()
            .all(|launch| view.event(&format!("{}/stdout:0", agent(launch))).is_some())
    });
    assert_eq!(view.parent(&agent(linked)), Some("task:sub"));
    assert_eq!(view.parent(&agent(ambiguous)), Some("root"));
    assert_eq!(view.parent(&agent(unlinked)), Some("root"));
    for event in &view.events {
        assert_eq!(
            view.parent(&event.agent_id),
            event.parent_agent_id.as_deref(),
            "{event:?}"
        );
    }
}

fn write_plan(fixture: &Fixture, tasks: Value) {
    write_atomic(
        &fixture.run_dir.join("plan.json"),
        json!({"validatedAt": STARTED, "tasks": tasks})
            .to_string()
            .as_bytes(),
    );
}

fn assignment(view: &View, id: &str) -> (Option<WorkerRole>, Option<String>, Vec<String>) {
    let worker = &view.workers[id];
    (
        worker.role,
        worker.phase.clone(),
        worker.assigned_files.clone(),
    )
}

#[tokio::test]
async fn native_tasks_take_role_phase_and_files_from_the_plan_task_in_their_description() {
    let fixture = Fixture::new();
    let viewer = fixture.start();
    write_plan(
        &fixture,
        json!([
            {"id": "R1", "phase": "revision", "files": ["src/a.rs"]},
            {"id": "X1", "phase": "otra", "files": []},
        ]),
    );
    thread::sleep(SETTLE);
    let link = |task: &str, plan_task_id: Option<&str>, role| {
        HostObservation::Task(TaskLink {
            task_id: task.into(),
            tool_use_id: format!("toolu_{task}"),
            parent_agent_id: "root".into(),
            role,
            plan_task_id: plan_task_id.map(str::to_owned),
            description: None,
        })
    };
    let finished = host_event(
        &fixture,
        uuid(1),
        "task:revisor",
        Some("root"),
        EventBody::Status(Status {
            state: StatusState::Completed,
            detail: None,
        }),
    );
    for observation in [
        link("revisor", Some("R1"), None),
        link("explorador", None, Some(WorkerRole::Exploration)),
        link("anonimo", None, None),
        link("perdido", Some("Z9"), Some(WorkerRole::Exploration)),
        link("otro", Some("X1"), None),
        HostObservation::Transcript(finished),
    ] {
        viewer.observe(&observation).await;
    }
    let view = fixture.wait("subagentes nativos", |view| {
        view.workers
            .get("task:revisor")
            .is_some_and(|worker| worker.state == WorkerState::Completed)
            && view.workers.len() == 5
    });
    let reviewer = view.workers["task:revisor"].clone();
    assert_eq!(
        assignment(&view, "task:revisor"),
        (
            Some(WorkerRole::Review),
            Some("revision".into()),
            vec!["src/a.rs".into()]
        )
    );
    assert_eq!(
        assignment(&view, "task:explorador"),
        (Some(WorkerRole::Exploration), None, Vec::new())
    );
    assert_eq!(assignment(&view, "task:anonimo"), (None, None, Vec::new()));
    assert_eq!(
        assignment(&view, "task:perdido"),
        (Some(WorkerRole::Exploration), None, Vec::new())
    );
    assert_eq!(
        assignment(&view, "task:otro"),
        (None, Some("otra".into()), Vec::new())
    );

    write_plan(
        &fixture,
        json!([
            {"id": "R1", "phase": "pistas", "files": ["src/b.rs", "src/c.rs"]},
            {"id": "Z9", "phase": "integracion", "files": ["src/d.rs"]},
        ]),
    );
    let view = fixture.wait("plan actualizado", |view| {
        view.workers["task:perdido"].phase.as_deref() == Some("integracion")
    });
    assert_eq!(
        assignment(&view, "task:revisor"),
        (
            Some(WorkerRole::Implementation),
            Some("pistas".into()),
            vec!["src/b.rs".into(), "src/c.rs".into()]
        )
    );
    let updated = &view.workers["task:revisor"];
    assert_eq!(
        (
            updated.state,
            updated.started_at,
            updated.duration_ms,
            updated.parent_id.as_deref()
        ),
        (
            WorkerState::Completed,
            reviewer.started_at,
            reviewer.duration_ms,
            Some("root")
        )
    );
    assert_eq!(
        assignment(&view, "task:perdido"),
        (
            Some(WorkerRole::Integration),
            Some("integracion".into()),
            vec!["src/d.rs".into()]
        )
    );
    assert_eq!(assignment(&view, "task:otro"), (None, None, Vec::new()));
    assert_eq!(
        assignment(&view, "task:explorador"),
        (Some(WorkerRole::Exploration), None, Vec::new())
    );
}

#[tokio::test]
async fn an_oversized_or_irregular_plan_never_assigns_native_tasks() {
    let fixture = Fixture::new();
    let viewer = fixture.start();
    let plan = fixture.run_dir.join("plan.json");
    fs::create_dir_all(&plan).unwrap();
    viewer
        .observe(&HostObservation::Task(TaskLink {
            task_id: "nativo".into(),
            tool_use_id: "toolu_nativo".into(),
            parent_agent_id: "root".into(),
            role: Some(WorkerRole::Exploration),
            plan_task_id: Some("R1".into()),
            description: None,
        }))
        .await;
    let fallback = (Some(WorkerRole::Exploration), None, Vec::new());
    let view = fixture.wait("subagente nativo", |view| {
        view.workers.contains_key("task:nativo")
    });
    assert_eq!(assignment(&view, "task:nativo"), fallback);
    thread::sleep(SETTLE);
    assert_eq!(assignment(&fixture.view(), "task:nativo"), fallback);

    fs::remove_dir(&plan).unwrap();
    let task = json!({"id": "R1", "phase": "revision", "files": ["src/a.rs"]});
    write_atomic(
        &plan,
        json!({"validatedAt": STARTED, "relleno": "x".repeat(1 << 20), "tasks": [task]})
            .to_string()
            .as_bytes(),
    );
    thread::sleep(SETTLE);
    assert_eq!(assignment(&fixture.view(), "task:nativo"), fallback);

    write_plan(&fixture, json!([task]));
    let view = fixture.wait("plan válido", |view| {
        view.workers["task:nativo"].phase.as_deref() == Some("revision")
    });
    assert_eq!(
        assignment(&view, "task:nativo"),
        (
            Some(WorkerRole::Review),
            Some("revision".into()),
            vec!["src/a.rs".into()]
        )
    );
}
