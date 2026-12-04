use orq_core::projection::{
    ClosedInteraction, FramePayload, InteractionOutcome, OpenedInteraction, Run, RunState,
};
use orq_engine::store::app::{AppStore, AppStoreError};
use uuid::Uuid;

use super::{Fixture, interaction, run_of, seqs, started_run};

#[test]
fn creation_records_a_starting_run_as_the_first_event() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    assert_eq!(run.state, RunState::Starting);
    assert_eq!(run.ended_at, None);
    let snapshot = store.snapshot(run.id).unwrap().unwrap();
    assert_eq!(snapshot.run, run);
    assert_eq!(snapshot.cursor, 1);
    assert_eq!(seqs(&store.replay(run.id).unwrap()), [1]);
}

#[test]
fn valid_transitions_emit_run_updates_and_terminal_states_end_the_run() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    for state in [
        RunState::Running,
        RunState::AwaitingInput,
        RunState::Idle,
        RunState::Running,
        RunState::Stopping,
    ] {
        let updated = run_of(store.transition(run.id, state).unwrap().unwrap());
        assert_eq!(updated.state, state);
        assert_eq!(updated.ended_at, None);
    }
    assert_eq!(store.transition(run.id, RunState::Stopping).unwrap(), None);
    let canceled = run_of(
        store
            .transition(run.id, RunState::Canceled)
            .unwrap()
            .unwrap(),
    );
    assert!(canceled.ended_at.is_some());
    assert_eq!(store.snapshot(run.id).unwrap().unwrap().run, canceled);
    assert_eq!(seqs(&store.replay(run.id).unwrap()), [1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn invalid_transitions_are_rejected_without_events() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    store.transition(run.id, RunState::Running).unwrap();
    assert!(rejected(store.transition(run.id, RunState::Starting)));
    store.transition(run.id, RunState::Stopping).unwrap();
    assert!(rejected(store.transition(run.id, RunState::Running)));
    store.transition(run.id, RunState::Completed).unwrap();
    assert!(rejected(store.transition(run.id, RunState::Running)));
    assert!(rejected(store.transition(run.id, RunState::Failed)));
    assert_eq!(store.snapshot(run.id).unwrap().unwrap().cursor, 4);
    assert!(matches!(
        store.transition(Uuid::new_v4(), RunState::Running),
        Err(AppStoreError::NotFound(_))
    ));
}

fn rejected<T>(result: Result<T, AppStoreError>) -> bool {
    matches!(result, Err(AppStoreError::InvalidTransition { .. }))
}

fn paused_run(store: &mut AppStore) -> Run {
    let run = started_run(store);
    store.transition(run.id, RunState::Running).unwrap();
    store.transition(run.id, RunState::Paused).unwrap();
    run
}

#[test]
fn turns_pause_and_a_paused_run_resumes_stops_or_ends() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    for from in [RunState::Running, RunState::Idle, RunState::AwaitingInput] {
        let run = started_run(&mut store);
        store.transition(run.id, from).unwrap();
        let paused = run_of(store.transition(run.id, RunState::Paused).unwrap().unwrap());
        assert_eq!((paused.state, paused.ended_at), (RunState::Paused, None));
        assert_eq!(store.transition(run.id, RunState::Paused).unwrap(), None);
    }
    for to in [
        RunState::Running,
        RunState::AwaitingInput,
        RunState::Stopping,
        RunState::Completed,
        RunState::Failed,
        RunState::Canceled,
        RunState::Interrupted,
    ] {
        let run = paused_run(&mut store);
        let left = run_of(store.transition(run.id, to).unwrap().unwrap());
        assert_eq!(left.state, to, "{to:?}");
        let ends = !matches!(
            to,
            RunState::Running | RunState::AwaitingInput | RunState::Stopping
        );
        assert_eq!(left.ended_at.is_some(), ends, "{to:?}");
    }
}

#[test]
fn only_a_turn_pauses_and_a_paused_run_never_idles_or_restarts() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let paused = paused_run(&mut store);
    for to in [RunState::Idle, RunState::Starting] {
        assert!(rejected(store.transition(paused.id, to)), "{to:?}");
    }
    store.transition(paused.id, RunState::Stopping).unwrap();
    for to in [RunState::Paused, RunState::Running] {
        assert!(rejected(store.transition(paused.id, to)), "{to:?}");
    }
    let run = started_run(&mut store);
    assert!(rejected(store.transition(run.id, RunState::Paused)));
    store.transition(run.id, RunState::Canceled).unwrap();
    assert!(rejected(store.transition(run.id, RunState::Paused)));
    assert_eq!(store.snapshot(run.id).unwrap().unwrap().cursor, 2);
}

#[test]
fn restart_interrupts_a_paused_run() {
    let fixture = Fixture::new();
    let paused = paused_run(&mut fixture.store());
    let mut store = fixture.store();
    let frames = store.recover_interrupted_runs().unwrap();
    assert_eq!(seqs(&frames), [4]);
    let interrupted = run_of(frames[0].clone());
    assert_eq!(interrupted.id, paused.id);
    assert_eq!(interrupted.state, RunState::Interrupted);
    assert!(interrupted.ended_at.is_some());
}

#[test]
fn session_reference_is_stored_and_published() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let run = started_run(&mut store);
    let session = "11111111-1111-4111-8111-111111111111";
    let command = format!("claude --resume {session}");
    let updated = run_of(
        store
            .set_session(run.id, Some(session), Some(&command))
            .unwrap()
            .unwrap(),
    );
    assert_eq!(updated.host_session_id.as_deref(), Some(session));
    assert_eq!(updated.resume_command.as_deref(), Some(command.as_str()));
    assert_eq!(
        store
            .set_session(run.id, Some(session), Some(&command))
            .unwrap(),
        None
    );
    assert_eq!(store.snapshot(run.id).unwrap().unwrap().run, updated);
}

#[test]
fn runs_list_newest_first() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let older = started_run(&mut store);
    store.transition(older.id, RunState::Failed).unwrap();
    let newer = started_run(&mut store);
    let ids: Vec<Uuid> = store
        .list_runs(newer.project_id)
        .unwrap()
        .iter()
        .map(|run| run.id)
        .collect();
    assert_eq!(ids, [newer.id, older.id]);
    assert!(store.list_runs(Uuid::new_v4()).unwrap().is_empty());
}

#[test]
fn restart_interrupts_orphaned_runs_and_expires_their_pending_interactions() {
    let fixture = Fixture::new();
    let pending = Uuid::new_v4();
    let answered = Uuid::new_v4();
    let (orphan, finished) = {
        let mut store = fixture.store();
        let finished = started_run(&mut store);
        store.transition(finished.id, RunState::Completed).unwrap();
        let orphan = started_run(&mut store);
        store
            .transition(orphan.id, RunState::AwaitingInput)
            .unwrap();
        store.append(orphan.id, interaction(answered)).unwrap();
        store.append(orphan.id, interaction(pending)).unwrap();
        let closed = ClosedInteraction {
            id: answered,
            outcome: InteractionOutcome::Answered,
        };
        store
            .append(orphan.id, FramePayload::InteractionClosed(closed))
            .unwrap();
        (orphan, store.snapshot(finished.id).unwrap().unwrap())
    };
    let mut store = fixture.store();
    let frames = store.recover_interrupted_runs().unwrap();
    assert_eq!(seqs(&frames), [6, 7]);
    assert_eq!(
        frames[0].payload,
        FramePayload::InteractionClosed(ClosedInteraction {
            id: pending,
            outcome: InteractionOutcome::Expired,
        })
    );
    let interrupted = run_of(frames[1].clone());
    assert_eq!(interrupted.state, RunState::Interrupted);
    assert!(interrupted.ended_at.is_some());
    assert_eq!(store.snapshot(orphan.id).unwrap().unwrap().run, interrupted);
    assert_eq!(store.snapshot(finished.run.id).unwrap().unwrap(), finished);
    assert!(store.recover_interrupted_runs().unwrap().is_empty());
    assert!(matches!(
        store.replay(orphan.id).unwrap()[3].payload,
        FramePayload::InteractionOpened(OpenedInteraction::Ref(_))
    ));
}
