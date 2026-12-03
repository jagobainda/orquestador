use std::fs;
use std::path::{Path, PathBuf};

use orq_core::event::TEXT_LIMIT;
use orq_core::projection::WorkerRole;
use orq_engine::providers::antigravity::transcript::conversation_source;
use orq_engine::providers::{TranscriptLocation, TranscriptSource};
use rusqlite::Connection;
use serde_json::json;

use super::{
    Case, LAUNCH, assert_bounded_and_redacted, context, envelope, event, fixture, io, normalize,
    offset_of, record, run, view,
};

const CONVERSATION: &str = "44444444-4444-4444-8444-444444444444";
const SCHEMA: &str = r#"
CREATE TABLE `battle_mode_infos` (`idx` integer, `data` blob, PRIMARY KEY (`idx`));
CREATE TABLE `executor_metadata` (`idx` integer, `data` blob, PRIMARY KEY (`idx`));
CREATE TABLE `gen_metadata` (`idx` integer, `data` blob, `size` integer NOT NULL DEFAULT 0, PRIMARY KEY (`idx`));
CREATE TABLE `parent_references` (`idx` integer, `data` blob, PRIMARY KEY (`idx`));
CREATE TABLE `steps` (
    `idx` integer,
    `step_type` integer NOT NULL DEFAULT 0,
    `status` integer NOT NULL DEFAULT 0,
    `has_subtrajectory` numeric NOT NULL DEFAULT false,
    `metadata` blob,
    `error_details` blob,
    `permissions` blob,
    `task_details` blob,
    `render_info` blob,
    `step_payload` blob,
    `step_format` integer NOT NULL DEFAULT 0,
    PRIMARY KEY (`idx`)
);
CREATE TABLE `trajectory_meta` (
    `trajectory_id` text,
    `cascade_id` text,
    `trajectory_type` integer,
    `source` integer,
    PRIMARY KEY (`trajectory_id`)
);
CREATE TABLE `trajectory_metadata_blob` (`id` text DEFAULT "main", `data` blob, PRIMARY KEY (`id`));
CREATE INDEX `idx_steps_status` ON `steps` (`status`);
CREATE INDEX `idx_steps_step_type` ON `steps` (`step_type`);
"#;

fn case() -> Case {
    let stdout = fixture("antigravity/stdout.jsonl");
    let mut case = Case::new(
        "antigravity-cli",
        run("antigravity-cli", stdout.clone(), Some(CONVERSATION)),
        io(&[], None),
        context(
            "antigravity",
            LAUNCH,
            WorkerRole::Implementation,
            "agy-demo",
        ),
    );
    let base = envelope(&case.context);
    let call = format!("{CONVERSATION}:1");
    case.projection = vec![
        event(
            &base,
            "stdout:0",
            "status",
            json!({"state": "running", "detail": null}),
        ),
        event(
            &base,
            format!("tool:{call}"),
            "tool_use",
            json!({"callId": call, "name": "run_command", "inputSummary": "echo hola", "console": null}),
        ),
        event(
            &base,
            format!("tool:{call}:result"),
            "tool_result",
            json!({"callId": call, "output": "hola\r\n", "isError": false}),
        ),
        event(
            &base,
            format!("step:{CONVERSATION}:2"),
            "message",
            json!({"speaker": "assistant", "text": "Hola, listo.", "provisional": false}),
        ),
        event(
            &base,
            format!("stdout:{}", offset_of(&stdout, r#"{"event":"result""#)),
            "result",
            json!({"scope": "turn", "outcome": "succeeded", "summary": "Hola, listo.", "exitCode": null}),
        ),
    ];
    case.sources = vec![("stdout", stdout)];
    case
}

fn conversations(home: &Path) -> PathBuf {
    home.join(".gemini")
        .join("antigravity-cli")
        .join("conversations")
}

fn conversation_db(home: &Path, cascade: &str) -> PathBuf {
    let dir = conversations(home);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{CONVERSATION}.db"));
    let database = Connection::open(&path).unwrap();
    let mode: String = database
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    database.execute_batch(SCHEMA).unwrap();
    database
        .execute(
            "INSERT INTO trajectory_meta (trajectory_id, cascade_id) VALUES (?1, ?2)",
            ["44444444-4444-4444-8444-444444444445", cascade],
        )
        .unwrap();
    database
        .execute("INSERT INTO steps (idx) VALUES (0)", [])
        .unwrap();
    drop(database);
    path
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn lookup(home: Option<&Path>, session: Option<&str>) -> Option<TranscriptSource> {
    conversation_source(
        &run(
            "antigravity-cli",
            fixture("antigravity/stdout.jsonl"),
            session,
        ),
        &io(&[], home),
    )
}

#[test]
fn antigravity_sources_follow_the_contract_and_finalize_provisional_steps() {
    case().check();
}

#[test]
fn antigravity_provisional_text_is_redacted_before_it_is_cut() {
    let case = case();
    let step = |state: &str, delta: String| {
        json!({"event": "step_update", "step_update": {"conversation_id": CONVERSATION, "step_index": 7, "state": state, "step_type": "agent_response", "text_delta": delta}})
            .to_string()
    };
    let lines = [
        step("ACTIVE", "x".repeat(TEXT_LIMIT - 10)),
        step("DONE", format!("sk-{}", "C".repeat(20))),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| record("stdout", offset as u64, line.as_bytes()))
        .collect();
    let mut context = case.context.clone();
    let observed = normalize(case.adapter, &mut context, &records);
    assert_bounded_and_redacted(&observed);
    let canonical = view(observed.last().unwrap());
    assert_eq!(canonical["content"]["provisional"], false);
    let text = canonical["content"]["text"].as_str().unwrap();
    assert!(!text.contains("sk-C"), "{}", &text[TEXT_LIMIT - 20..]);
}

#[test]
fn antigravity_conversation_database_is_verified_read_only_without_sidecars() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("perfil #1 %41 ñ");
    let database = conversation_db(&home, CONVERSATION);
    let before = fs::read(&database).unwrap();
    assert_eq!(
        listing(&conversations(&home)),
        [format!("{CONVERSATION}.db")]
    );

    assert_eq!(
        lookup(Some(&home), Some(CONVERSATION)),
        Some(TranscriptSource {
            identity: "conversation".into(),
            priority: 1,
            location: TranscriptLocation::VendorLookup(database.clone()),
        })
    );
    assert_eq!(
        listing(&conversations(&home)),
        [format!("{CONVERSATION}.db")]
    );
    assert_eq!(fs::read(&database).unwrap(), before);
}

#[test]
fn antigravity_conversation_lookup_ignores_unverified_or_unsafe_locations() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("perfil");
    let other = "55555555-5555-4555-8555-555555555555";
    assert_eq!(lookup(Some(&home), Some(CONVERSATION)), None);

    let database = conversation_db(&home, other);
    for session in [
        None,
        Some(CONVERSATION),
        Some(other),
        Some("../44444444-4444-4444-8444-444444444444"),
        Some("*"),
    ] {
        assert_eq!(lookup(Some(&home), session), None, "{session:?}");
    }
    fs::remove_file(&database).unwrap();
    fs::write(&database, "no es una base SQLite").unwrap();
    assert_eq!(lookup(Some(&home), Some(CONVERSATION)), None);

    conversation_db(&dir.path().join("valida"), CONVERSATION);
    assert!(lookup(Some(&dir.path().join("valida")), Some(CONVERSATION)).is_some());
    for home in [None, Some(Path::new("valida"))] {
        assert_eq!(lookup(home, Some(CONVERSATION)), None);
    }
}
