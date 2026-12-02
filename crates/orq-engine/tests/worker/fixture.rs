use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::process::{self, Command, Stdio};
use std::thread;
use std::time::Duration;

pub(super) const MODE: &str = "ORQ_A7_FIXTURE";
pub(super) const MODEL: &str = "ORQ_A7_MODEL";
pub(super) const REPORT: &str = "ORQ_A7_REPORT";
pub(super) const BRIEF_REF: &str = "ORQ_A7_BRIEF_REF";
pub(super) const ARGS: [&str; 4] = [
    "--exact",
    "--ignored",
    "--nocapture",
    "fixture::fake_worker",
];

#[test]
#[ignore]
fn fake_worker() {
    match env::var(MODE).as_deref() {
        Ok("trabajador") => work(),
        Ok("nieto") => thread::sleep(Duration::from_secs(120)),
        _ => {}
    }
}

fn work() {
    let mut stdin = Vec::new();
    io::stdin().read_to_end(&mut stdin).unwrap();
    let brief = match env::var_os(BRIEF_REF) {
        Some(path) if stdin.is_empty() => fs::read_to_string(path).unwrap(),
        Some(_) => process::exit(9),
        None => String::from_utf8(stdin).unwrap(),
    };
    println!("cwd: {}", env::current_dir().unwrap().display());
    println!("{brief}");
    eprintln!("diagnóstico: ñandú — 漢字");
    let directives = directives(&brief);
    let report = env::var(REPORT).unwrap();
    if directives.contains_key("HIJO") {
        let grandchild = Command::new(env::current_exe().unwrap())
            .args(ARGS)
            .env(MODE, "nieto")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
            .id();
        fs::write(format!("{report}.hijo"), grandchild.to_string()).unwrap();
    }
    if let Some(seconds) = directives.get("DORMIR") {
        thread::sleep(Duration::from_secs_f64(seconds.parse().unwrap()));
    }
    if !directives.contains_key("SIN_INFORME") {
        let model = env::var(MODEL).unwrap();
        fs::write(
            &report,
            format!("# Informe\n\nEstado: completado\nModelo: {model}\n\n{brief}"),
        )
        .unwrap();
    }
    process::exit(
        directives
            .get("SALIDA")
            .map_or(0, |code| code.parse().unwrap()),
    );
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
