use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::thread;
use std::time::Duration;

const SCRIPT_ENV: &str = "ORQ_FAKE_HOST_SCRIPT";
const LOG_ENV: &str = "ORQ_FAKE_HOST_LOG";
const ARGV_ENV: &str = "ORQ_FAKE_HOST_ARGV";
const RUN_DIR_ENV: &str = "ORQ_APP_RUN_DIR";
const GATE_POLL: Duration = Duration::from_millis(50);
const STDIN_CLOSED: i32 = 3;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let session = args
        .windows(2)
        .find(|pair| pair[0] == "--session-id" || pair[0] == "--resume")
        .map(|pair| pair[1].clone())
        .unwrap_or_default();
    let script = fs::read_to_string(env::var_os(SCRIPT_ENV).unwrap()).unwrap();
    let mut launches = OpenOptions::new()
        .create(true)
        .append(true)
        .open(env::var_os(ARGV_ENV).unwrap())
        .unwrap();
    writeln!(launches, "{}", args.join("\t")).unwrap();
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(env::var_os(LOG_ENV).unwrap())
        .unwrap();
    let mut input = io::stdin().lock().lines();
    let mut stdout = io::stdout().lock();
    let mut received = String::new();
    let mut children: Vec<Child> = Vec::new();
    for step in script.lines() {
        let (operation, argument) = step.split_once(' ').unwrap_or((step, ""));
        match operation {
            "expect" => loop {
                let Some(Ok(line)) = input.next() else {
                    process::exit(STDIN_CLOSED);
                };
                writeln!(log, "{line}").unwrap();
                if line.contains(argument) {
                    received = line;
                    break;
                }
            },
            "emit" => {
                let line = argument
                    .replace("{session}", &session)
                    .replace("{request_id}", &field(&received, "request_id"))
                    .replace("{uuid}", &field(&received, "uuid"));
                writeln!(stdout, "{line}").unwrap();
                stdout.flush().unwrap();
            }
            "echo" => {
                writeln!(stdout, "{received}").unwrap();
                stdout.flush().unwrap();
            }
            "run" => {
                let mut parts = argument.split('\t');
                let program = parts.next().unwrap();
                let child = Command::new(program)
                    .args(parts)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                children.push(child);
            }
            "wait" => {
                for mut child in children.drain(..) {
                    child.wait().unwrap();
                }
            }
            "file" => {
                let (name, content) = argument.split_once(' ').unwrap();
                let run_dir = PathBuf::from(env::var_os(RUN_DIR_ENV).unwrap());
                let partial = run_dir.join(format!("{name}.partial"));
                fs::write(&partial, content).unwrap();
                fs::rename(partial, run_dir.join(name)).unwrap();
            }
            "gate" => {
                while !Path::new(argument).exists() {
                    thread::sleep(GATE_POLL);
                }
            }
            "eof" => {
                for line in input.by_ref() {
                    writeln!(log, "{}", line.unwrap()).unwrap();
                }
            }
            "exit" => process::exit(argument.parse().unwrap()),
            _ => panic!("{step}"),
        }
    }
}

fn field(line: &str, name: &str) -> String {
    let marker = format!("\"{name}\":\"");
    line.find(&marker)
        .map(|start| start + marker.len())
        .and_then(|start| {
            line[start..]
                .find('"')
                .map(|end| line[start..start + end].to_owned())
        })
        .unwrap_or_default()
}
