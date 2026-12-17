#![cfg(windows)]

use std::env;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use orq_engine::supervisor::process::{
    CommandSpec, FileProcess, StopReason, pid_is_alive, resolve_executable, spawn_files,
    validate_argv,
};

mod fixture;
mod piped;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(8);

fn logs(spec: &CommandSpec, root: &Path) -> FileProcess {
    spawn_files(
        spec,
        File::create(root.join("stdout.log")).unwrap(),
        File::create(root.join("stderr.log")).unwrap(),
    )
    .unwrap()
}

fn deadline() -> Instant {
    Instant::now() + STARTUP_TIMEOUT
}

fn wait_pid(path: &Path) -> u32 {
    let until = deadline();
    loop {
        if let Ok(pid) = fs::read_to_string(path).and_then(|value| {
            value
                .parse()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }) {
            return pid;
        }
        assert!(Instant::now() < until, "{}", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

fn assert_gone(pids: &[u32]) {
    let until = deadline();
    while pids.iter().copied().any(pid_is_alive) {
        assert!(Instant::now() < until, "{pids:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn shim_rejects_cmd_metacharacters_and_nul() {
    let shim = Path::new("C:/npm/codex.CMD");
    for ch in ['&', '|', '<', '>', '^', '%', '!', '"', '\r', '\n'] {
        let arg = format!("C:/Mis repos/ñandú{ch}x");
        assert_eq!(
            validate_argv(shim, std::slice::from_ref(&arg))
                .unwrap_err()
                .to_string(),
            format!("argumento con metacaracteres de cmd.exe no permitido: {arg:?}")
        );
    }
    assert_eq!(
        validate_argv(shim, &["a\"b\r\nc".into()])
            .unwrap_err()
            .to_string(),
        r#"argumento con metacaracteres de cmd.exe no permitido: "a\"b\r\nc""#
    );
    assert_eq!(
        validate_argv(shim, &["'ñ\t&".into()])
            .unwrap_err()
            .to_string(),
        r#"argumento con metacaracteres de cmd.exe no permitido: "'ñ\t&""#
    );
    validate_argv(shim, &["C:/Mis repos/ñandú (一);'".into()]).unwrap();
    let native = Path::new("C:/npm/codex.exe");
    validate_argv(native, &["texto & | < > ^ % ! \"\r\n".into()]).unwrap();
    for path in [shim, native, Path::new("C:/bad\0.exe")] {
        assert_eq!(
            validate_argv(path, &["text\0".into()])
                .unwrap_err()
                .to_string(),
            "argumento con byte nulo"
        );
    }
}

#[test]
fn resolves_real_claude_and_preserves_utf8_arguments_through_known_shims() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path().join("fake npm 漢字");
    let claude = root.join("claude.CMD");
    let real_claude = root.join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe");
    let codex = root.join("codex.bat");
    let codex_entry = root.join(r"node_modules\@openai\codex\bin\codex.js");
    let kimi = root.join("kimi.cmd");
    let kimi_entry = root.join(r"node_modules\@moonshot-ai\kimi-code\dist\main.mjs");
    fs::create_dir_all(real_claude.parent().unwrap()).unwrap();
    for entry in [&codex_entry, &kimi_entry] {
        fs::create_dir_all(entry.parent().unwrap()).unwrap();
        fs::write(entry, b"").unwrap();
    }
    for shim in [&claude, &codex, &kimi] {
        fs::write(shim, b"@exit /b 31\r\n").unwrap();
    }
    fs::copy(env::current_exe().unwrap(), &real_claude).unwrap();
    fs::copy(env::current_exe().unwrap(), root.join("node.exe")).unwrap();
    assert_eq!(resolve_executable(&claude).unwrap(), claude);

    for (shim, first_arg) in [
        (claude, "--exact".to_owned()),
        (codex, codex_entry.display().to_string()),
        (kimi, kimi_entry.display().to_string()),
    ] {
        let mut spec = fixture::spec(&root, "args");
        spec.executable = shim;
        spec.args.extend([
            "ñandú — 漢字 (uno)".into(),
            "C:\\Mis repos\\".into(),
            String::new(),
        ]);
        let result = logs(&spec, &root)
            .wait_until(deadline(), || Ok(false))
            .unwrap();
        assert_eq!(result.status.unwrap().code(), Some(0));
        let actual: Vec<String> =
            serde_json::from_slice(&fs::read(root.join("args.json")).unwrap()).unwrap();
        assert_eq!(actual[0], first_arg);
        assert_eq!(
            &actual[actual.len() - 3..],
            &spec.args[spec.args.len() - 3..]
        );
    }
}

#[test]
fn resolves_native_and_shim_from_explicit_ambient_path() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let path_dir = root.join("fake PATH");
    fs::create_dir(&path_dir).unwrap();
    fs::write(path_dir.join("codex.cmd"), b"@exit /b 31\r\n").unwrap();
    fs::copy(env::current_exe().unwrap(), path_dir.join("fixture.exe")).unwrap();
    let mut spec = fixture::spec(root, "lookup");
    spec.env_set
        .push(("PATH".into(), env::join_paths([path_dir]).unwrap()));
    spec.env_set.push(("PATHEXT".into(), ".EXE;.CMD".into()));
    let result = logs(&spec, root)
        .wait_until(deadline(), || Ok(false))
        .unwrap();
    assert_eq!(result.status.unwrap().code(), Some(0));
}

#[test]
fn rejects_unknown_or_unresolved_shims() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut spec = fixture::spec(root, "sleep");
    for name in ["untrusted.cmd", "claude.cmd", "codex.bat", "kimi.cmd"] {
        spec.executable = root.join(name);
        fs::write(&spec.executable, b"@exit /b 0\r\n").unwrap();
        let error = spawn_files(
            &spec,
            File::create(root.join("stdout.log")).unwrap(),
            File::create(root.join("stderr.log")).unwrap(),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().starts_with("shim npm no reconocido: "));
    }
}

#[test]
fn large_utf8_stdin_logs_and_exit_codes() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let brief = "Encargo: ñandú — 漢字\n".repeat(32_768).into_bytes();
    let mut spec = fixture::spec(root, "echo");
    spec.env_remove
        .extend(["pAtH".into(), "oRq_A6_rEmOvE".into()]);
    spec.env_set
        .push(("ORQ_A6_REMOVE".into(), "temporary value".into()));
    spec.env_set.push(("ORQ_A6_EXIT".into(), "0".into()));
    let mut process = logs(&spec, root);
    process.write_stdin(brief.clone()).unwrap();
    let result = process.wait_until(deadline(), || Ok(false)).unwrap();
    assert_eq!(result.reason, StopReason::Exited);
    assert_eq!(result.status.unwrap().code(), Some(0));
    assert_eq!(fs::read(root.join("body.txt")).unwrap(), brief);
    assert!(
        fs::read(root.join("stdout.log"))
            .unwrap()
            .windows(brief.len())
            .any(|window| window == brief)
    );
    assert!(
        fs::read_to_string(root.join("stderr.log"))
            .unwrap()
            .contains("diagnóstico")
    );

    for code in [1, 3, 259] {
        spec.env_set.last_mut().unwrap().1 = code.to_string().into();
        let result = logs(&spec, root)
            .wait_until(deadline(), || Ok(false))
            .unwrap();
        assert_eq!(result.reason, StopReason::Exited);
        assert_eq!(result.status.unwrap().code(), Some(code));
        assert!(root.join("body.txt").is_file());
    }
}

#[test]
fn timeout_kills_child_and_grandchild_while_writing_stdin() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let mut process = logs(&fixture::spec(root, "tree"), root);
    process
        .write_stdin("漢字".repeat(100_000).into_bytes())
        .unwrap();
    let pids = [
        process.pid(),
        wait_pid(&root.join("branch.pid")),
        wait_pid(&root.join("leaf.pid")),
    ];
    assert!(pids.into_iter().all(pid_is_alive));
    assert_eq!(
        process.wait_timeout(Duration::from_millis(10)).unwrap(),
        None
    );
    let started = Instant::now();
    let result = process
        .wait_until(started + Duration::from_millis(100), || Ok(false))
        .unwrap();
    assert_eq!(result.reason, StopReason::TimedOut);
    assert!(result.status.is_some());
    assert!(started.elapsed() < STARTUP_TIMEOUT);
    assert_gone(&pids);
}

#[test]
fn gives_file_cancellation_priority_and_kills_own_tree() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let process = logs(&fixture::spec(root, "tree"), root);
    let pids = [
        process.pid(),
        wait_pid(&root.join("branch.pid")),
        wait_pid(&root.join("leaf.pid")),
    ];
    let marker = root.join("meta.cancelar");
    fs::write(&marker, "cancelar").unwrap();
    let result = process
        .wait_until(Instant::now(), || marker.try_exists())
        .unwrap();
    fs::remove_file(&marker).unwrap();
    assert_eq!(result.reason, StopReason::Cancelled);
    assert_gone(&pids);
}

#[test]
fn drops_owned_tree_after_failed_callback() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let process = logs(&fixture::spec(root, "tree"), root);
    let pids = [
        process.pid(),
        wait_pid(&root.join("branch.pid")),
        wait_pid(&root.join("leaf.pid")),
    ];
    let failure = process
        .wait_until(deadline(), || Err(io::Error::other("callback")))
        .unwrap_err();
    assert_eq!(failure.to_string(), "callback");
    assert_gone(&pids);
}

#[test]
fn preserves_leader_exit_when_descendants_hold_logs_open() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let process = logs(&fixture::spec(root, "exit_with_child"), root);
    let result = process.wait_until(deadline(), || Ok(false)).unwrap();
    assert_eq!(result.reason, StopReason::Exited);
    assert_eq!(result.status.unwrap().code(), Some(3));
    assert_gone(&[wait_pid(&root.join("leaf.pid"))]);
}

#[test]
fn nested_job_cancellation_leaves_outer_job_and_its_sibling_alive() {
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let mut outer = logs(&fixture::spec(root, "nested"), root);
    assert_eq!(wait_pid(&root.join("nested.ok")), 1);
    let sibling = wait_pid(&root.join("sibling.pid"));
    assert!(pid_is_alive(outer.pid()));
    assert!(pid_is_alive(sibling));
    outer.terminate_tree().unwrap();
    assert!(outer.wait_timeout(STARTUP_TIMEOUT).unwrap().is_some());
    assert_gone(&[outer.pid(), sibling]);
}

#[test]
fn liveness_treats_pid_zero_as_gone_and_a_protected_process_as_alive() {
    const SYSTEM_PID: u32 = 4;
    assert!(!pid_is_alive(0));
    assert!(pid_is_alive(SYSTEM_PID));
    assert!(pid_is_alive(std::process::id()));
}
