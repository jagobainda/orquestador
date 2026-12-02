use std::fs;
use std::thread;

use orq_core::event::{EventBody, Message, Speaker};
use orq_core::projection::{Worker, WorkerRole, WorkerState};
use serde_json::json;

use super::{
    Fixture, LAUNCH, SESSION, SETTLE, STARTED, agent, append, fixture_lines, uuid, with,
    write_atomic,
};

#[test]
fn worker_appearing_midway_is_followed_as_its_logs_grow_in_chunks() {
    let fixture = Fixture::new();
    let mut live = fixture.timeline.subscribe();
    let _viewer = fixture.start();
    write_atomic(
        &fixture.run_dir.join("plan.json"),
        json!({"validatedAt": STARTED, "tasks": [{"id": "T1", "phase": "pistas", "files": ["src/main.rs"]}]})
            .to_string()
            .as_bytes(),
    );
    thread::sleep(SETTLE);
    assert!(fixture.view().workers.is_empty());

    let worker = agent(LAUNCH);
    let line = |offset: u64| format!("{worker}/stdout:{offset}");
    let stdout = fixture.stdout(LAUNCH);
    fs::write(&stdout, b"Inicio\r\nparcial sin").unwrap();
    fs::write(fixture.stderr(LAUNCH), b"aviso en stderr\n").unwrap();
    let record = fixture.record(LAUNCH, "desconocida", "ejemplo");
    fixture.launch(&record);
    let view = fixture.wait("primera línea", |view| {
        view.text(&line(0)) == Some("Inicio")
            && view.text(&format!("{worker}/stderr:0")) == Some("aviso en stderr")
    });
    let expected = Worker {
        id: worker.clone(),
        parent_id: Some("root".into()),
        phase: Some("pistas".into()),
        role: Some(WorkerRole::Implementation),
        provider: "ejemplo".into(),
        model: Some("modelo-demo".into()),
        effort: Some("high".into()),
        selection_reason: Some("Calidad demostrada".into()),
        state: WorkerState::Running,
        started_at: Some(STARTED.parse().unwrap()),
        duration_ms: None,
        exit_code: None,
        assigned_files: vec!["src/main.rs".into()],
        report: None,
    };
    assert_eq!(view.workers[&worker], expected);
    let event = view.event(&line(0)).unwrap();
    assert_eq!(
        (
            event.agent_id.as_str(),
            event.parent_agent_id.as_deref(),
            event.role
        ),
        (
            worker.as_str(),
            Some("root"),
            Some(WorkerRole::Implementation)
        )
    );
    thread::sleep(SETTLE);
    assert_eq!(fixture.view().events.len(), 2);

    append(&stdout, b" fin\n\xff\xfe libre\n");
    fixture.wait("línea completada y UTF-8 no válido", |view| {
        view.text(&line(8)) == Some("parcial sin fin")
            && view.text(&line(24)) == Some("\u{FFFD}\u{FFFD} libre")
    });

    fixture.launch(&with(
        &record,
        json!({"state": "completed", "endedAt": "2026-01-02T10:00:05Z", "exitCode": 0, "report": "Informe final"}),
    ));
    let view = fixture.wait("trabajador terminado", |view| {
        view.workers[&worker].state == WorkerState::Completed
    });
    assert_eq!(
        view.workers[&worker],
        Worker {
            state: WorkerState::Completed,
            duration_ms: Some(5000),
            exit_code: Some(0),
            report: Some("Informe final".into()),
            ..expected
        }
    );
    view.assert_single_versions();

    let frames = fixture.frames();
    let delivered: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert_eq!(delivered, frames[1..]);
    assert!(frames.iter().zip(1..).all(|(frame, seq)| frame.seq == seq));
}

#[test]
fn replaced_transcript_is_reread_from_the_start_without_duplicates() {
    let fixture = Fixture::new();
    let _viewer = fixture.start();
    let lines = fixture_lines("claude/stdout.jsonl");
    let stdout = fixture.stdout(LAUNCH);
    fs::write(&stdout, lines[..3].concat()).unwrap();
    fixture.launch(&fixture.record(LAUNCH, "claude-cli", "claude"));
    let id = |suffix: u32, index: &str| format!("{}/{}{index}", agent(LAUNCH), uuid(suffix));
    fixture.wait("primeras líneas", |view| {
        view.event(&id(3, ":0")).is_some()
    });

    let earlier = format!(
        "{}\n",
        json!({"type": "user", "message": {"role": "user", "content": "Contexto previo"}, "parent_tool_use_id": null, "uuid": uuid(20), "session_id": SESSION})
    );
    write_atomic(
        &stdout,
        [earlier.as_str(), &lines[..4].concat()].concat().as_bytes(),
    );
    fixture.wait("archivo reemplazado", |view| {
        view.event(&id(4, "")).is_some() && view.text(&id(20, ":0")) == Some("Contexto previo")
    });
    thread::sleep(SETTLE);
    let view = fixture.view();
    view.assert_single_versions();
    assert_eq!(view.events.len(), 5);
}

#[test]
fn overlong_line_is_discarded_up_to_its_line_feed() {
    let fixture = Fixture::new();
    let _viewer = fixture.start();
    let stdout = fixture.stdout(LAUNCH);
    let mut bytes = vec![b'x'; (16 << 20) + 10];
    bytes.extend_from_slice("\ndespués\n".as_bytes());
    fs::write(&stdout, &bytes).unwrap();
    fixture.launch(&fixture.record(LAUNCH, "desconocida", "ejemplo"));
    let after = bytes.len() - "después\n".len();
    let view = fixture.wait("línea posterior", |view| {
        view.text(&format!("{}/stdout:{after}", agent(LAUNCH))) == Some("después")
    });
    assert_eq!(view.events.len(), 1);
}

#[test]
fn two_sources_of_one_worker_publish_each_event_once() {
    let fixture = Fixture::new();
    let _viewer = fixture.start();
    fs::write(
        fixture.stdout(LAUNCH),
        fixture_lines("claude/stdout.jsonl").concat(),
    )
    .unwrap();
    fixture.launch(&with(
        &fixture.record(LAUNCH, "claude-cli", "claude"),
        json!({"sessionId": SESSION}),
    ));
    let id = |suffix: u32, index: &str| format!("{}/{}{index}", agent(LAUNCH), uuid(suffix));
    fixture.wait("stdout", |view| view.event(&id(15, "")).is_some());
    fixture.claude_session();
    fixture.wait("sesión posterior", |view| {
        view.text(&id(13, ":0")) == Some("Nota guardada solo en disco.")
    });
    thread::sleep(SETTLE);
    let view = fixture.view();
    view.assert_single_versions();
    assert_eq!(view.events.len(), 15);
}

#[test]
fn provisional_text_is_replaced_by_the_canonical_event_with_the_same_id() {
    let fixture = Fixture::new();
    let _viewer = fixture.start();
    let lines = fixture_lines("codex/stdout.jsonl");
    let stdout = fixture.stdout(LAUNCH);
    fs::write(&stdout, lines[..4].concat()).unwrap();
    fixture.launch(&fixture.record(LAUNCH, "codex-cli", "codex"));
    let said = |text: &str, provisional: bool| {
        EventBody::Message(Message {
            speaker: Speaker::Assistant,
            text: text.into(),
            provisional,
        })
    };
    let view = fixture.wait("texto provisional", |view| {
        view.events
            .iter()
            .any(|event| event.body == said("Lectura", true))
    });
    let id = view
        .events
        .iter()
        .find(|event| event.body == said("Lectura", true))
        .unwrap()
        .id
        .clone();
    for (line, text, provisional) in [(4, "Lectura termi", true), (5, "Lectura terminada.", false)]
    {
        append(&stdout, lines[line].as_bytes());
        fixture.wait(text, |view| {
            view.event(&id).unwrap().body == said(text, provisional)
        });
    }
    append(&stdout, lines[6].as_bytes());
    thread::sleep(SETTLE);
    let view = fixture.view();
    assert_eq!(view.versions[&id], 3);
    let messages = view
        .events
        .iter()
        .filter(|event| matches!(event.body, EventBody::Message(_)))
        .count();
    assert_eq!(messages, 1);
}
