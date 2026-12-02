use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use orq_core::event::{EventBody, Message, Speaker};
use serde_json::json;

use super::{
    Fixture, LAUNCH, SESSION, SETTLE, agent, append, fixture_lines, uuid, with, write_atomic,
};

const CODEX: &str = "77777777-7777-4777-8777-777777777777";
const OTHER: &str = "88888888-8888-4888-8888-888888888888";

#[test]
fn restarted_viewer_rebuilds_the_same_timeline_without_duplicates() {
    let fixture = Fixture::new();
    fixture.claude_session();
    let claude = fixture.stdout(LAUNCH);
    fs::write(&claude, fixture_lines("claude/stdout.jsonl").concat()).unwrap();
    fs::write(
        fixture.stdout(CODEX),
        fixture_lines("codex/stdout.jsonl").concat(),
    )
    .unwrap();
    fixture.launch(&with(
        &fixture.record(LAUNCH, "claude-cli", "claude"),
        json!({"sessionId": SESSION}),
    ));
    fixture.launch(&fixture.record(CODEX, "codex-cli", "codex"));
    let canonical = EventBody::Message(Message {
        speaker: Speaker::Assistant,
        text: "Lectura terminada.".into(),
        provisional: false,
    });
    let id = |suffix: u32, index: &str| format!("{}/{}{index}", agent(LAUNCH), uuid(suffix));
    let viewer = fixture.start();
    fixture.wait("ambos trabajadores", |view| {
        view.event(&id(15, "")).is_some()
            && view.event(&id(13, ":0")).is_some()
            && view.events.iter().any(|event| event.body == canonical)
    });
    thread::sleep(SETTLE);
    viewer.stop();
    let before = fixture.frames();

    let viewer = fixture.start();
    thread::sleep(SETTLE * 2);
    assert_eq!(fixture.frames(), before);

    append(
        &claude,
        format!(
            "{}\n",
            json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": "Después del reinicio"}]}, "parent_tool_use_id": null, "uuid": uuid(16), "session_id": SESSION})
        )
        .as_bytes(),
    );
    fixture.wait("línea nueva", |view| {
        view.text(&id(16, ":0")) == Some("Después del reinicio")
    });
    thread::sleep(SETTLE);
    let view = fixture.view();
    view.assert_single_versions();
    assert_eq!(fixture.frames().len(), before.len() + 1);
    viewer.stop();
}

#[test]
fn stop_joins_the_thread_and_releases_the_sources() {
    let fixture = Fixture::new();
    let viewer = fixture.start();
    let stdout = fixture.stdout(LAUNCH);
    fs::write(&stdout, b"uno\n").unwrap();
    fixture.launch(&fixture.record(LAUNCH, "desconocida", "ejemplo"));
    fixture.wait("primera línea", |view| view.events.len() == 1);

    let stopping = Instant::now();
    viewer.stop();
    assert!(stopping.elapsed() < Duration::from_secs(2));
    let before = fixture.frames();
    append(&stdout, b"dos\n");
    fixture.launch(&fixture.record(OTHER, "desconocida", "ejemplo"));
    thread::sleep(SETTLE);
    assert_eq!(fixture.frames(), before);
    fs::remove_file(&stdout).unwrap();
    fs::remove_dir_all(&fixture.run_dir).unwrap();
}

#[test]
fn invalid_or_foreign_records_are_ignored() {
    let fixture = Fixture::new();
    let _viewer = fixture.start();
    let workers = fixture.run_dir.join("workers");
    fs::write(fixture.stdout(LAUNCH), b"uno\n").unwrap();
    let record = fixture.record(LAUNCH, "desconocida", "ejemplo").to_string();
    for name in [
        "no-es-uuid.json".to_owned(),
        format!("{}.json", LAUNCH.replace('-', "")),
        format!("{OTHER}.json"),
        format!("{LAUNCH}.txt"),
    ] {
        write_atomic(&workers.join(name), record.as_bytes());
    }
    write_atomic(&workers.join(format!("{CODEX}.json")), b"{no es json");
    let directory = "99999999-9999-4999-8999-999999999999";
    fixture.launch(&with(
        &fixture.record(directory, "desconocida", "ejemplo"),
        json!({"stdoutPath": fixture.run_dir, "stderrPath": workers}),
    ));
    fixture.wait("registro válido", |view| {
        view.workers.contains_key(&agent(directory))
    });
    thread::sleep(SETTLE);
    let view = fixture.view();
    assert_eq!(view.workers.len(), 1);
    assert!(view.events.is_empty());
}
