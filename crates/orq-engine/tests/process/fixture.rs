use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{self, Child, Command};
use std::thread;
use std::time::Duration;

use orq_engine::supervisor::process::{CommandSpec, StopReason, pid_is_alive, resolve_executable};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{assert_gone, deadline, logs, wait_pid};

const FIXTURE_ARGS: [&str; 4] = ["--exact", "--ignored", "--nocapture", "fixture::fake_cli"];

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

fn spawn_descendant(mode: &str) -> Child {
    Command::new(env::current_exe().unwrap())
        .args(FIXTURE_ARGS)
        .env("ORQ_A6_FIXTURE", mode)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .unwrap()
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
    let Ok(mode) = env::var("ORQ_A6_FIXTURE") else {
        return;
    };
    let data = env::var_os("ORQ_DATA_DIR").unwrap();
    let root = Path::new(&data);
    assert_eq!(env::current_dir().unwrap(), root);
    match mode.as_str() {
        "args" => {
            let args: Vec<_> = env::args().skip(1).collect();
            fs::write(root.join("args.json"), serde_json::to_vec(&args).unwrap()).unwrap();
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
            spawn_descendant("branch").wait().unwrap();
        }
        "branch" => {
            publish_pid(root, "branch.pid");
            spawn_descendant("leaf").wait().unwrap();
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
            let _leaf = spawn_descendant("leaf");
            wait_pid(&root.join("leaf.pid"));
            process::exit(3);
        }
        "nested" => nested(root),
        mode => panic!("{mode}"),
    }
}

fn nested(root: &Path) {
    let inner_root = root.join("worker");
    fs::create_dir(&inner_root).unwrap();
    let mut sibling = spawn_descendant("sibling");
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
