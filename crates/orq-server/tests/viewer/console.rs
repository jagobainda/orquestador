use std::fs;

use orq_core::event::{ConsoleOutcome, EventBody};
use orq_core::projection::WorkerState;

use super::{Fixture, LAUNCH, agent};

#[test]
fn launched_claude_console_ends_under_the_worker_and_its_native_child() {
    let fixture = Fixture::new();
    let viewer = fixture.start();
    fs::copy(
        super::fixture("claude/background.jsonl"),
        fixture.stdout(LAUNCH),
    )
    .unwrap();
    fixture.launch(&fixture.record(LAUNCH, "claude-cli", "claude"));
    viewer.stop();
    let view = fixture.view();
    let worker = agent(LAUNCH);
    for (call, owner, outcome) in [
        ("shell_root", worker.as_str(), ConsoleOutcome::Succeeded),
        ("shell_child", "task:child1", ConsoleOutcome::Failed),
    ] {
        let start = view
            .events
            .iter()
            .find(|event| matches!(&event.body, EventBody::ToolUse(tool) if tool.call_id == call))
            .unwrap();
        let end = view
            .event(&format!("{worker}/console_ended:{call}"))
            .unwrap();
        assert_eq!(start.agent_id, owner);
        assert_eq!(end.agent_id, owner);
        assert!(
            matches!(&start.body, EventBody::ToolUse(tool) if tool.console.as_ref().is_some_and(|console| console.background))
        );
        assert!(matches!(&end.body, EventBody::ConsoleEnded(ended) if ended.outcome == outcome));
        assert_eq!(view.workers[owner].state, WorkerState::Running);
    }
    assert_eq!(view.parent("task:child1"), Some(worker.as_str()));
    assert_eq!(view.workers.len(), 2);
    view.assert_single_versions();
}
