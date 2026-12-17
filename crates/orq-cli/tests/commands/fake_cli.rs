use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process;
use std::thread;
use std::time::Duration;

const RESPONSES: &str = "ORQ_A13_RESPUESTAS";

fn main() {
    let name = env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().to_lowercase())
        })
        .unwrap_or_default();
    let args: Vec<String> = env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    if first == Some("--version") {
        println!("{name} 9.9.9 (falso)");
        return;
    }
    if name == "codex" && first == Some("app-server") {
        return app_server();
    }
    if name == "kimi" && first == Some("web") {
        return web(&args);
    }
    if name == "claude" && args.iter().any(|arg| arg == "/usage") {
        print!("{}", response("claude-usage.jsonl").unwrap_or_default());
        return;
    }
    if name == "agy" {
        let file = match args.as_slice() {
            [models] if models == "models" => Some("agy-models.tsv"),
            [prompt, usage, output, json]
                if prompt == "-p"
                    && usage == "/usage"
                    && output == "--output-format"
                    && json == "json" =>
            {
                Some("agy-usage.jsonl")
            }
            _ => None,
        };
        if let Some(file) = file {
            let Some(body) = response(file) else {
                process::exit(1);
            };
            println!("{body}");
            return;
        }
    }
    work(&args);
}

fn response(name: &str) -> Option<String> {
    let dir = PathBuf::from(env::var_os(RESPONSES)?);
    fs::read_to_string(dir.join(name)).ok()
}

fn app_server() {
    let stdout = io::stdout();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let (Some(id), Some(method)) = (
            number_after(&line, "\"id\":"),
            text_after(&line, "\"method\":\""),
        ) else {
            continue;
        };
        let result = response(&format!("codex-{}.json", method.replace('/', "_")))
            .unwrap_or_else(|| "{}".into())
            .replace(['\r', '\n'], " ");
        let mut stdout = stdout.lock();
        writeln!(stdout, "{{\"id\":{id},\"result\":{}}}", result.trim()).unwrap();
        stdout.flush().unwrap();
    }
}

fn web(args: &[String]) {
    let port = args
        .iter()
        .position(|arg| arg == "--port")
        .and_then(|index| args.get(index + 1))
        .unwrap();
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    println!("Puerto: {}", listener.local_addr().unwrap().port());
    println!("Token: prueba");
    io::stdout().flush().unwrap();
    let (mut stream, _) = listener.accept().unwrap();
    let mut request = String::new();
    for line in BufReader::new(stream.try_clone().unwrap()).lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        request.push_str(&line);
        request.push('\n');
    }
    let path = request.split_whitespace().nth(1).unwrap_or_default();
    let authorized = request
        .lines()
        .any(|line| line.eq_ignore_ascii_case("authorization: Bearer prueba"));
    let file = match path {
        "/api/v1/oauth/usage" => Some("kimi_api_v1_oauth_usage.json"),
        "/api/v1/models" => Some("kimi_api_v1_models.json"),
        _ => None,
    };
    let (status, body) = match file.filter(|_| authorized).and_then(response) {
        Some(body) => ("200 OK", body),
        None => ("404 Not Found", String::new()),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

fn number_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = &line[line.find(key)? + key.len()..];
    let end = rest
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

fn text_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = &line[line.find(key)? + key.len()..];
    Some(&rest[..rest.find('"')?])
}

fn work(args: &[String]) {
    let mut brief = String::new();
    io::stdin().read_to_string(&mut brief).unwrap();
    let value_after = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|index| args.get(index + 1))
    };
    println!("{{\"type\":\"falso\",\"argv\":{}}}", args.len());
    let directives: HashMap<&str, &str> = brief
        .lines()
        .filter(|line| {
            line.contains('=')
                || (!line.is_empty() && line.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
        })
        .map(|line| line.split_once('=').unwrap_or((line, "")))
        .collect();
    if let Some(seconds) = directives.get("DORMIR") {
        thread::sleep(Duration::from_secs_f64(seconds.parse().unwrap()));
    }
    if !directives.contains_key("SIN_INFORME") {
        let model = value_after("-m").map_or("", String::as_str);
        println!(
            "{{\"type\":\"item.completed\",\"item\":{{\"id\":\"informe\",\"type\":\"agent_message\",\"text\":\"# Informe\\n\\nModelo: {model}\"}}}}"
        );
    }
    process::exit(
        directives
            .get("SALIDA")
            .map_or(0, |code| code.parse().unwrap()),
    );
}
