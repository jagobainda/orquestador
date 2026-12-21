use std::env;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use orq_engine::providers::{
    AdapterError, CommandRequest, CommandRunner, ProcessSession, RECORD_LIMIT, SessionRequest,
};
use orq_engine::supervisor::process::{CAPTURE_LIMIT, SystemCommands, pid_is_alive};

use super::{STARTUP_TIMEOUT, assert_gone, fixture, wait_pid};

const MISSING: &str = "orq-a6b-ausente";

fn executable() -> String {
    env::current_exe().unwrap().display().to_string()
}

fn command(root: &Path, mode: &str, stdin: Option<Vec<u8>>, timeout: Duration) -> CommandRequest {
    CommandRequest {
        executable: executable(),
        args: fixture::args(root, mode),
        stdin,
        timeout,
        ..CommandRequest::default()
    }
}

fn session_request(root: &Path, mode: &str, stdin: bool, merge_stderr: bool) -> SessionRequest {
    SessionRequest {
        executable: executable(),
        args: fixture::args(root, mode),
        stdin,
        merge_stderr,
    }
}

fn session(root: &Path, mode: &str, stdin: bool, merge_stderr: bool) -> Box<dyn ProcessSession> {
    SystemCommands
        .spawn(&session_request(root, mode, stdin, merge_stderr))
        .unwrap()
}

fn lines_before(session: &mut dyn ProcessSession, expected: &str) -> Vec<String> {
    let mut previous = Vec::new();
    loop {
        let line = session.read_line(STARTUP_TIMEOUT).unwrap().unwrap();
        if line == expected {
            return previous;
        }
        previous.push(line);
    }
}

fn tree_pids(root: &Path) -> [u32; 3] {
    ["tree.pid", "branch.pid", "leaf.pid"].map(|name| wait_pid(&root.join(name)))
}

#[test]
fn run_drains_both_streams_and_bounds_the_capture() {
    let data = tempfile::tempdir().unwrap();
    let input = "ñandú — 漢字";
    let output = SystemCommands::provider_io()
        .commands
        .run(&command(
            data.path(),
            "capture",
            Some(input.as_bytes().to_vec()),
            STARTUP_TIMEOUT,
        ))
        .unwrap();
    let limit = usize::try_from(CAPTURE_LIMIT).unwrap();
    assert_eq!(output.exit_code, Some(7));
    assert_eq!(output.stdout.len(), limit);
    assert_eq!(output.stderr.len(), limit);
    let marker = format!("input:{input}");
    let start = output
        .stdout
        .windows(marker.len())
        .position(|window| window == marker.as_bytes())
        .unwrap()
        + marker.len();
    assert!(output.stdout[start..].iter().all(|&byte| byte == b'o'));
    assert!(output.stderr.iter().all(|&byte| byte == b'e'));
}

#[test]
fn run_uses_null_stdin_and_reports_a_missing_executable() {
    let data = tempfile::tempdir().unwrap();
    let output = SystemCommands
        .run(&command(data.path(), "close", None, STARTUP_TIMEOUT))
        .unwrap();
    assert_eq!(output.exit_code, Some(0));
    assert!(data.path().join("stdin.eof").is_file());

    let missing = AdapterError::Unavailable(format!("no se encuentra '{MISSING}' en PATH"));
    let mut request = command(data.path(), "close", None, STARTUP_TIMEOUT);
    request.executable = MISSING.into();
    assert_eq!(SystemCommands.run(&request), Err(missing.clone()));
    let mut request = session_request(data.path(), "close", true, true);
    request.executable = MISSING.into();
    assert_eq!(SystemCommands.spawn(&request).err(), Some(missing));
}

#[test]
fn run_applies_the_requested_cwd_and_environment_to_the_child() {
    let data = tempfile::tempdir().unwrap();
    let cwd = data.path().join("repo");
    fs::create_dir(&cwd).unwrap();
    let mut request = command(data.path(), "context", None, STARTUP_TIMEOUT);
    request.cwd = Some(cwd.clone());
    request.env = vec![("ORQ_A6_CONTEXT".into(), "fixture value".into())];
    let output = SystemCommands.run(&request).unwrap();
    assert_eq!(
        output.exit_code,
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(cwd.join("command-context")).unwrap(),
        "fixture value"
    );
}

#[test]
fn run_returns_at_leader_exit_and_kills_detached_descendants() {
    let data = tempfile::tempdir().unwrap();
    let output = SystemCommands
        .run(&command(data.path(), "detach", None, STARTUP_TIMEOUT))
        .unwrap();
    assert_eq!(output.exit_code, Some(5));
    assert_gone(&[wait_pid(&data.path().join("leaf.pid"))]);
}

#[test]
fn run_timeout_kills_child_and_grandchild_with_blocked_stdin() {
    let data = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let result = SystemCommands.run(&command(
        data.path(),
        "tree",
        Some(vec![b'x'; 1024 * 1024]),
        Duration::from_secs(3),
    ));
    assert_eq!(
        result,
        Err(AdapterError::Timeout("sin respuesta en 3 s".into()))
    );
    assert!(started.elapsed() < STARTUP_TIMEOUT);
    assert_gone(&tree_pids(data.path()));
}

#[test]
fn session_reads_rpc_lines_across_timeouts_until_eof() {
    for merge_stderr in [false, true] {
        let data = tempfile::tempdir().unwrap();
        let mut rpc = session(data.path(), "rpc", true, merge_stderr);
        rpc.write(b"primera\n").unwrap();
        let previous = lines_before(rpc.as_mut(), "ready");
        assert_eq!(
            previous.last().is_some_and(|line| line == "diagnostic"),
            merge_stderr
        );
        assert_eq!(
            rpc.read_line(Duration::from_millis(100)),
            Err(AdapterError::Timeout("sin respuesta en 0 s".into()))
        );
        rpc.write(b"segunda\n").unwrap();
        for expected in [Some("ñ"), Some(""), Some("final\u{fffd}"), None, None] {
            assert_eq!(rpc.read_line(STARTUP_TIMEOUT).unwrap().as_deref(), expected);
        }
        rpc.close(STARTUP_TIMEOUT);
    }
}

#[test]
fn session_skips_lines_over_the_limit_and_keeps_reading() {
    let data = tempfile::tempdir().unwrap();
    let mut output = session(data.path(), "long_lines", false, false);
    lines_before(output.as_mut(), "antes");
    let mut next = || output.read_line(STARTUP_TIMEOUT).unwrap();
    let longest = next().unwrap();
    assert!(
        longest.len() == RECORD_LIMIT && longest.bytes().all(|byte| byte == b'x'),
        "{}",
        longest.len()
    );
    let after = next();
    assert!(
        after.as_deref() == Some("despues"),
        "{:?}",
        after.map(|line| line.len())
    );
    assert_eq!(next(), None);
    output.close(STARTUP_TIMEOUT);
}

#[test]
fn session_close_ends_stdin_and_waits_for_a_graceful_exit() {
    for stdin in [true, false] {
        let data = tempfile::tempdir().unwrap();
        let mut child = session(data.path(), "close", stdin, false);
        let written = child.write(b"request\n");
        if stdin {
            written.unwrap();
        } else {
            assert_eq!(
                written,
                Err(AdapterError::Unavailable("stdin ya está cerrado".into()))
            );
        }
        let started = Instant::now();
        child.close(Duration::from_secs(60));
        assert!(started.elapsed() < STARTUP_TIMEOUT);
        assert_eq!(
            fs::read_to_string(data.path().join("stdin.eof")).unwrap(),
            "1"
        );
        assert_eq!(child.read_line(STARTUP_TIMEOUT), Ok(None));
        assert_eq!(
            child.write(b"late\n"),
            Err(AdapterError::Unavailable("stdin ya está cerrado".into()))
        );
        child.close(Duration::ZERO);
    }
}

#[test]
fn session_close_and_drop_kill_a_hung_tree() {
    for close_first in [true, false] {
        let data = tempfile::tempdir().unwrap();
        let mut child = session(data.path(), "tree", true, false);
        let pids = tree_pids(data.path());
        assert!(pids.into_iter().all(pid_is_alive));
        let started = Instant::now();
        if close_first {
            child.close(Duration::from_millis(150));
        }
        drop(child);
        assert!(started.elapsed() < STARTUP_TIMEOUT);
        assert_gone(&pids);
    }
}
