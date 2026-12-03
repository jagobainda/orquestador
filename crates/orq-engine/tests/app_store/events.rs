use std::fs;
use std::thread;

use orq_core::event::{INPUT_SUMMARY_LIMIT, TEXT_LIMIT};
use orq_core::interaction::{InteractionKind, InteractionRef};
use orq_core::projection::{FramePayload, OpenedInteraction, WorkerState};
use orq_core::secrets::REDACTED;
use orq_engine::store::app::{AppStoreError, EventPage};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Fixture, interaction, message, run_of, seqs, started_run, transcript, worker};

const SECRET: &str = "sk-SINTETICO0123456789abcdef";
const APPENDS_PER_WRITER: u64 = 100;

#[test]
fn concurrent_writers_allocate_gapless_unique_sequences() {
    let fixture = Fixture::new();
    let run_id = started_run(&mut fixture.store()).id;
    let writers = [fixture.store(), fixture.store()];
    thread::scope(|scope| {
        for (writer, mut store) in writers.into_iter().enumerate() {
            scope.spawn(move || {
                for index in 0..APPENDS_PER_WRITER {
                    let text = format!("escritor {writer} evento {index}");
                    store.append(run_id, message(run_id, &text)).unwrap();
                }
            });
        }
    });
    let store = fixture.store();
    let expected: Vec<u64> = (1..=2 * APPENDS_PER_WRITER + 1).collect();
    assert_eq!(seqs(&store.replay(run_id).unwrap()), expected);
    assert_eq!(
        store.snapshot(run_id).unwrap().unwrap().cursor,
        2 * APPENDS_PER_WRITER + 1
    );
}

#[test]
fn cursor_pages_follow_the_sequence_after_the_given_watermark() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    for index in 0..4 {
        store
            .append(run.id, message(run.id, &format!("mensaje {index}")))
            .unwrap();
    }
    let page = |after, limit| {
        let EventPage {
            events,
            next,
            has_more,
        } = store.events_after(run.id, after, limit).unwrap();
        (seqs(&events), next, has_more)
    };
    assert_eq!(page(0, 2), (vec![1, 2], 2, true));
    assert_eq!(page(2, 3), (vec![3, 4, 5], 5, false));
    assert_eq!(page(1, 4), (vec![2, 3, 4, 5], 5, false));
    assert_eq!(page(5, 10), (vec![], 5, false));
    assert_eq!(page(9, 10), (vec![], 9, false));
    assert_eq!(
        store.events_after(run.id, 0, 500).unwrap().events,
        store.replay(run.id).unwrap()
    );
}

#[test]
fn the_worker_tree_is_rebuilt_identically_after_reopening() {
    let fixture = Fixture::new();
    let launch = "launch:33333333-3333-4333-8333-333333333333";
    let (run, snapshot, replay) = {
        let mut store = fixture.store();
        let run = started_run(&mut store);
        for payload in [
            FramePayload::WorkerUpserted(worker("root", WorkerState::Running, None)),
            FramePayload::WorkerUpserted(worker(launch, WorkerState::Running, None)),
            message(run.id, "Inicio el trabajo."),
            FramePayload::WorkerUpserted(worker(launch, WorkerState::Completed, Some("Listo"))),
        ] {
            store.append(run.id, payload).unwrap();
        }
        let replay = store.replay(run.id).unwrap();
        (
            run.clone(),
            store.snapshot(run.id).unwrap().unwrap(),
            replay,
        )
    };
    assert_eq!(snapshot.run, run);
    assert_eq!(snapshot.cursor, 5);
    assert_eq!(
        snapshot.workers,
        [
            worker("root", WorkerState::Running, None),
            worker(launch, WorkerState::Completed, Some("Listo")),
        ]
    );
    let store = fixture.store();
    assert_eq!(store.snapshot(run.id).unwrap().unwrap(), snapshot);
    assert_eq!(store.replay(run.id).unwrap(), replay);
}

#[test]
fn opened_interactions_are_stored_as_references_and_run_updates_are_reserved() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    let id = Uuid::new_v4();
    let reference = FramePayload::InteractionOpened(OpenedInteraction::Ref(InteractionRef {
        id,
        kind: InteractionKind::Permission,
    }));
    assert_eq!(
        store.append(run.id, interaction(id)).unwrap().payload,
        reference
    );
    assert_eq!(store.replay(run.id).unwrap()[1].payload, reference);
    assert!(matches!(
        store.append(run.id, FramePayload::RunUpdated(run.clone())),
        Err(AppStoreError::Rejected(_))
    ));
    assert_eq!(store.snapshot(run.id).unwrap().unwrap().cursor, 2);
}

#[test]
fn secrets_are_redacted_and_text_is_bounded_before_reaching_disk() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    let long = format!("{SECRET} {}", "é".repeat(TEXT_LIMIT));
    let summary = format!("{SECRET} {}", "é".repeat(INPUT_SUMMARY_LIMIT));
    let report = format!("Informe con {SECRET}");
    let frames = [
        store.append(run.id, message(run.id, &long)).unwrap(),
        store
            .append(
                run.id,
                transcript(
                    run.id,
                    "tool_use",
                    json!({"callId": "c1", "name": "Bash", "inputSummary": summary, "console": {"command": summary, "description": long, "background": false}}),
                ),
            )
            .unwrap(),
        store
            .append(
                run.id,
                FramePayload::WorkerUpserted(worker(
                    "root",
                    WorkerState::Running,
                    Some(report.as_str()),
                )),
            )
            .unwrap(),
    ];
    let command = format!("claude --resume {SECRET}");
    let session = run_of(
        store
            .set_session(run.id, None, Some(&command))
            .unwrap()
            .unwrap(),
    );
    assert_eq!(
        session.resume_command,
        Some(format!("claude --resume {REDACTED}"))
    );
    let data: Vec<Value> = frames
        .iter()
        .map(|frame| serde_json::to_value(&frame.payload).unwrap()["data"].clone())
        .collect();
    let text = data[0]["content"]["text"].as_str().unwrap();
    let input = data[1]["content"]["inputSummary"].as_str().unwrap();
    assert!(text.starts_with(REDACTED) && text.len() <= TEXT_LIMIT);
    assert!(text.len() > TEXT_LIMIT - 2);
    assert!(input.starts_with(REDACTED) && input.len() <= INPUT_SUMMARY_LIMIT);
    let console = &data[1]["content"]["console"];
    let command = console["command"].as_str().unwrap();
    let description = console["description"].as_str().unwrap();
    assert!(command.starts_with(REDACTED) && command.len() <= INPUT_SUMMARY_LIMIT);
    assert!(description.starts_with(REDACTED) && description.len() > INPUT_SUMMARY_LIMIT);
    assert_eq!(data[2]["report"], format!("Informe con {REDACTED}"));
    assert_eq!(store.replay(run.id).unwrap()[1..4], frames);
    drop(store);
    for entry in fs::read_dir(fixture.root.path()).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(
            !bytes
                .windows(SECRET.len())
                .any(|window| window == SECRET.as_bytes())
        );
    }
}
