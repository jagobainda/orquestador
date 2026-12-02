use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::process::{self, Command, Stdio};
use std::thread;
use std::time::Duration;

const GRANDCHILD: &str = "--nieto";
const GRANDCHILD_SLEEP: Duration = Duration::from_secs(120);

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args == [GRANDCHILD] {
        thread::sleep(GRANDCHILD_SLEEP);
        return;
    }
    let (Some(model), Some(report)) = (value(&args, "--modelo"), value(&args, "--salida")) else {
        eprintln!("uso: fake-worker --modelo MODELO --salida RUTA [--esfuerzo ESFUERZO]");
        process::exit(2);
    };
    let effort = value(&args, "--esfuerzo").unwrap_or("None");
    let mut brief = String::new();
    io::stdin().read_to_string(&mut brief).unwrap();
    let directives = directives(&brief);
    if directives.contains_key("HIJO") {
        let grandchild = Command::new(env::current_exe().unwrap())
            .arg(GRANDCHILD)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
            .id();
        fs::write(format!("{report}.hijo"), grandchild.to_string()).unwrap();
    }
    if let Some(text) = directives.get("ECO") {
        println!("{text}");
    }
    if let Some(seconds) = directives.get("DORMIR") {
        thread::sleep(Duration::from_secs_f64(seconds.trim().parse().unwrap()));
    }
    fs::write(
        report,
        format!("# Informe\n\nEstado: completado\nModelo: {model} {effort}\n\n{brief}"),
    )
    .unwrap();
    process::exit(
        directives
            .get("SALIDA")
            .map_or(0, |code| code.trim().parse().unwrap()),
    );
}

fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|index| args.get(index + 1))
        .map(String::as_str)
}

fn directives(brief: &str) -> HashMap<&str, &str> {
    brief
        .lines()
        .filter(|line| line.contains('=') || is_upper(line))
        .map(|line| line.split_once('=').unwrap_or((line, "")))
        .collect()
}

fn is_upper(line: &str) -> bool {
    line.chars().any(char::is_uppercase) && !line.chars().any(char::is_lowercase)
}
