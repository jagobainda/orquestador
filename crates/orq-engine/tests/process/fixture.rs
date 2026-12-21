use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use orq_engine::providers::RECORD_LIMIT;
use orq_engine::supervisor::process::{CommandSpec, StopReason, pid_is_alive, resolve_executable};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{assert_gone, deadline, logs, wait_pid};

const FIXTURE_ARGS: [&str; 4] = ["--exact", "--ignored", "--nocapture", "fixture::fake_cli"];
const TARGET_PREFIX: &str = "orq-a6-fixture=";

pub(super) fn spec(root: &Path, mode: &str) -> CommandSpec {
    let mut spec = CommandSpec::new(env::current_exe().unwrap());
    spec.args = FIXTURE_ARGS.into_iter().map(str::to_owned).collect();
    spec.cwd = Some(root.to_owned());
    spec.env_set = vec![
        ("ORQ_DATA_DIR".into(), root.as_os_str().into()),
        ("ORQ_A6_FIXTURE".into(), mode.into()),
    ];
    spec
}

pub(super) fn args(root: &Path, mode: &str) -> Vec<String> {
    let target = format!("{TARGET_PREFIX}{}", root.join(mode).display());
    FIXTURE_ARGS
        .into_iter()
        .map(str::to_owned)
        .chain([target])
        .collect()
}

fn descendant(root: &Path, mode: &str) -> Command {
    let fixture = spec(root, mode);
    let mut command = Command::new(fixture.executable);
    command
        .args(fixture.args)
        .current_dir(root)
        .envs(fixture.env_set)
        .creation_flags(CREATE_NO_WINDOW);
    command
}

fn spawn_descendant(root: &Path, mode: &str) -> Child {
    descendant(root, mode).spawn().unwrap()
}

fn publish_pid(root: &Path, name: &str) {
    fs::write(root.join(name), process::id().to_string()).unwrap();
}

fn sleep() {
    thread::sleep(Duration::from_secs(30));
}

#[test]
#[ignore]
fn fake_cli() {
    let Some((root, mode)) = target() else {
        return;
    };
    let root = root.as_path();
    match mode.as_str() {
        "args" => {
            let args: Vec<_> = env::args().skip(1).collect();
            fs::write(root.join("args.json"), serde_json::to_vec(&args).unwrap()).unwrap();
        }
        "context" => {
            fs::write("command-context", env::var("ORQ_A6_CONTEXT").unwrap()).unwrap();
        }
        "lookup" => {
            let path_dir = root.join("fake PATH");
            for (name, filename) in [("fixture", "fixture.exe"), ("codex", "codex.cmd")] {
                assert_eq!(resolve_executable(name).unwrap(), path_dir.join(filename));
            }
        }
        "echo" => {
            assert!(env::var_os("PATH").is_none());
            assert_eq!(env::var("ORQ_A6_REMOVE").unwrap(), "temporary value");
            let mut input = Vec::new();
            io::stdin().read_to_end(&mut input).unwrap();
            fs::write(root.join("body.txt"), &input).unwrap();
            io::stdout().write_all(&input).unwrap();
            eprintln!("diagnóstico");
            process::exit(env::var("ORQ_A6_EXIT").unwrap().parse().unwrap());
        }
        "tree" => {
            publish_pid(root, "tree.pid");
            spawn_descendant(root, "branch").wait().unwrap();
        }
        "branch" => {
            publish_pid(root, "branch.pid");
            spawn_descendant(root, "leaf").wait().unwrap();
        }
        "leaf" => {
            publish_pid(root, "leaf.pid");
            sleep();
        }
        "sibling" => {
            publish_pid(root, "sibling.pid");
            sleep();
        }
        "exit_with_child" => {
            let _leaf = spawn_descendant(root, "leaf");
            wait_pid(&root.join("leaf.pid"));
            process::exit(3);
        }
        "detach" => {
            let (stdout, stderr) = (io::stdout(), io::stderr());
            for handle in [stdout.as_handle(), stderr.as_handle()] {
                stop_inheriting(handle).unwrap();
            }
            descendant(root, "leaf")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            wait_pid(&root.join("leaf.pid"));
            process::exit(5);
        }
        "nested" => nested(root),
        "capture" => capture(),
        "rpc" => rpc(),
        "long_lines" => long_lines(),
        "close" => {
            io::copy(&mut io::stdin(), &mut io::sink()).unwrap();
            fs::write(root.join("stdin.eof"), "1").unwrap();
            process::exit(0);
        }
        mode => panic!("{mode}"),
    }
}

#[allow(unsafe_code)]
fn stop_inheriting(handle: BorrowedHandle<'_>) -> io::Result<()> {
    if unsafe { SetHandleInformation(handle.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn target() -> Option<(PathBuf, String)> {
    if let Some(target) =
        env::args().find_map(|arg| arg.strip_prefix(TARGET_PREFIX).map(PathBuf::from))
    {
        let mode = target.file_name()?.to_str()?.to_owned();
        return Some((target.parent()?.to_owned(), mode));
    }
    let mode = env::var("ORQ_A6_FIXTURE").ok()?;
    let root = PathBuf::from(env::var_os("ORQ_DATA_DIR").unwrap());
    assert_eq!(env::current_dir().unwrap(), root);
    Some((root, mode))
}

fn nested(root: &Path) {
    let inner_root = root.join("worker");
    fs::create_dir(&inner_root).unwrap();
    let mut sibling = spawn_descendant(root, "sibling");
    let worker = logs(&spec(&inner_root, "tree"), &inner_root);
    let pids = [
        worker.pid(),
        wait_pid(&inner_root.join("branch.pid")),
        wait_pid(&inner_root.join("leaf.pid")),
    ];
    assert!(pids.into_iter().all(pid_is_alive));
    assert_eq!(
        worker.wait_until(deadline(), || Ok(true)).unwrap().reason,
        StopReason::Cancelled
    );
    assert_gone(&pids);
    assert!(pid_is_alive(sibling.id()));
    fs::write(root.join("nested.ok"), "1").unwrap();
    sibling.wait().unwrap();
}

fn capture() {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input).unwrap();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    stdout.write_all(b"input:").unwrap();
    stdout.write_all(&input).unwrap();
    for _ in 0..80 {
        stdout.write_all(&[b'o'; 65_536]).unwrap();
        stderr.write_all(&[b'e'; 65_536]).unwrap();
    }
    stdout.flush().unwrap();
    process::exit(7);
}

fn rpc() {
    let mut input = io::stdin().lock().lines();
    let mut stdout = io::stdout().lock();
    assert_eq!(input.next().unwrap().unwrap(), "primera");
    eprintln!("diagnostic");
    stdout.write_all(b"ready\r\n\xc3").unwrap();
    stdout.flush().unwrap();
    assert_eq!(input.next().unwrap().unwrap(), "segunda");
    stdout.write_all(b"\xb1\r\n\nfinal\xff").unwrap();
    stdout.flush().unwrap();
    process::exit(0);
}

fn long_lines() {
    let mut stdout = io::stdout().lock();
    stdout.write_all(b"antes\n").unwrap();
    for length in [RECORD_LIMIT, RECORD_LIMIT + 1] {
        stdout.write_all(&vec![b'x'; length]).unwrap();
        stdout.write_all(b"\n").unwrap();
    }
    stdout.write_all(b"despues").unwrap();
    stdout.flush().unwrap();
    process::exit(0);
}
