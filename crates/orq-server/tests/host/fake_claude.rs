use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process;
use std::thread;
use std::time::Duration;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    fs::write("args.txt", args.join("\n")).unwrap();
    let environment: Vec<String> = env::vars_os()
        .map(|(name, value)| format!("{}={}", name.to_string_lossy(), value.to_string_lossy()))
        .collect();
    fs::write("env.txt", environment.join("\n")).unwrap();
    fs::write("pid.txt", process::id().to_string()).unwrap();
    let session = args
        .windows(2)
        .find(|pair| pair[0] == "--session-id" || pair[0] == "--resume")
        .map(|pair| pair[1].clone())
        .unwrap_or_default();
    let run_dir = env::var("ORQ_APP_RUN_DIR").unwrap_or_default();
    let script = fs::read_to_string("fake-claude.txt").unwrap();
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open("stdin.jsonl")
        .unwrap();
    let mut input = io::stdin().lock().lines();
    let mut stdout = io::stdout().lock();
    let mut request_id = String::new();
    let mut uuid = String::new();
    let mut fill = String::new();
    for step in script.lines() {
        let (operation, argument) = step.split_once(' ').unwrap_or((step, ""));
        match operation {
            "expect" => loop {
                let Some(Ok(line)) = input.next() else {
                    process::exit(3);
                };
                writeln!(log, "{line}").unwrap();
                if line.contains(argument) {
                    request_id = field(&line, "request_id").unwrap_or(request_id);
                    uuid = field(&line, "uuid").unwrap_or(uuid);
                    break;
                }
            },
            "emit" => {
                let line = argument
                    .replace("{session}", &session)
                    .replace("{request_id}", &request_id)
                    .replace("{uuid}", &uuid)
                    .replace("{fill}", &fill);
                writeln!(stdout, "{line}").unwrap();
                stdout.flush().unwrap();
            }
            "fill" => fill = "x".repeat(argument.parse().unwrap()),
            "file" => {
                let (name, content) = argument.split_once(' ').unwrap();
                let path = Path::new(&run_dir).join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                let content = content.replace("{run_dir}", &run_dir.replace('\\', "\\\\"));
                fs::write(path, format!("{content}\n")).unwrap();
            }
            "eof" => {
                for line in input.by_ref() {
                    writeln!(log, "{}", line.unwrap()).unwrap();
                }
            }
            "await" => {
                while !Path::new(argument).exists() {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            "hang" => thread::sleep(Duration::from_secs(60)),
            "exit" => process::exit(argument.parse().unwrap()),
            _ => panic!("{step}"),
        }
    }
}

fn field(line: &str, name: &str) -> Option<String> {
    let marker = format!("\"{name}\":\"");
    let start = line.find(&marker)? + marker.len();
    let end = line[start..].find('"')? + start;
    Some(line[start..end].to_owned())
}
