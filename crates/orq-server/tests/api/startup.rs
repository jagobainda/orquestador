use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_server::{ServerOptions, StartError, bind};

use crate::{App, WAIT, data_dir, options};

const BINARY: &str = env!("CARGO_BIN_EXE_orq-server");
const PORT_ENV: &str = "ORQ_PORT";

struct Launched {
    child: Child,
    port: u16,
    path: String,
}

impl Drop for Launched {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn server(data: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command
        .env("ORQ_DATA_DIR", data)
        .env_remove(PORT_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn launch(mut command: Command) -> Launched {
    let mut child = command.spawn().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = stdout.read_line(&mut line);
        let _ = sender.send(line);
    });
    let Ok(line) = receiver.recv_timeout(WAIT) else {
        let _ = child.kill();
        panic!("the server did not print its launch line");
    };
    let address = line
        .strip_prefix("URL: http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("unexpected launch line {line:?}"));
    let (port, path) = address.split_once('/').unwrap();
    let token = path.strip_prefix("auth?token=").unwrap();
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
    Launched {
        child,
        port: port.parse().unwrap(),
        path: format!("/{path}"),
    }
}

fn exchange(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn refused(command: &mut Command, code: i32) -> Output {
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + WAIT;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the server kept running instead of refusing to start");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    output
}

#[test]
fn binary_prints_one_launch_line_and_serves_the_bound_port() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("datos");
    let mut by_flag = server(&data);
    by_flag
        .env(PORT_ENV, "no-es-un-puerto")
        .args(["--port", "0"]);
    let launched = launch(by_flag);
    assert_ne!(launched.port, 0);
    let exchanged = exchange(launched.port, &launched.path);
    assert!(exchanged.starts_with("HTTP/1.1 303 "), "{exchanged}");
    assert!(
        exchanged
            .to_ascii_lowercase()
            .contains(&format!("set-cookie: orq_{}=", launched.port))
    );
    assert!(exchange(launched.port, &launched.path).starts_with("HTTP/1.1 401 "));
    assert_eq!(
        fs::read_to_string(data.join("proveedores.json")).unwrap(),
        DEFAULT_PROVIDERS
    );
    assert!(data.join("server.lock").is_file());

    let second = refused(server(&data).args(["--port", "0"]), 1);
    let diagnostic = String::from_utf8_lossy(&second.stderr).into_owned();
    assert!(diagnostic.contains("Ya hay un servidor"), "{diagnostic}");

    let other = dir.path().join("otros");
    let busy = refused(
        server(&other).args(["--port", &launched.port.to_string()]),
        1,
    );
    let diagnostic = String::from_utf8_lossy(&busy.stderr).into_owned();
    assert!(
        diagnostic.contains(&format!("puerto {}", launched.port)),
        "{diagnostic}"
    );
    drop(launched);

    let mut by_environment = server(&data);
    by_environment.env(PORT_ENV, "0");
    let relaunched = launch(by_environment);
    assert!(exchange(relaunched.port, &relaunched.path).starts_with("HTTP/1.1 303 "));
}

#[test]
fn binary_rejects_an_invalid_port_with_code_two() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("datos");
    for arguments in [
        vec!["--port", "no-es-un-puerto"],
        vec!["--port", "70000"],
        vec!["--port"],
        vec!["--puerto", "0"],
    ] {
        refused(server(&data).args(arguments), 2);
    }
    for value in ["no-es-un-puerto", "70000", "-1"] {
        refused(server(&data).env(PORT_ENV, value), 2);
    }
    assert!(!data.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn default_configuration_is_installed_without_overwriting() {
    let app = App::new().await;
    let data = app.data();
    assert_eq!(
        fs::read_to_string(data.join("proveedores.json")).unwrap(),
        DEFAULT_PROVIDERS
    );
    assert_eq!(
        fs::read_to_string(data.join("politica.json")).unwrap(),
        DEFAULT_POLICY
    );
    let listed = app.get("/api/v1/providers").await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json()["providers"].as_array().unwrap().len(), 4);

    let edited = DEFAULT_PROVIDERS.replacen("\"habilitado\": true", "\"habilitado\": false", 1);
    assert_ne!(edited, DEFAULT_PROVIDERS);
    let dir = app.close();
    fs::write(data.join("proveedores.json"), &edited).unwrap();
    let reopened = App::open(dir, None)
        .await
        .map_err(|(_, error)| error)
        .unwrap();
    assert_eq!(
        fs::read_to_string(data.join("proveedores.json")).unwrap(),
        edited
    );
    assert_eq!(
        reopened.get("/api/v1/providers").await.json()["providers"][0]["enabled"],
        false
    );

    let partial = tempfile::tempdir().unwrap();
    let partial_data = data_dir(partial.path());
    fs::create_dir_all(&partial_data).unwrap();
    fs::write(partial_data.join("politica.json"), "{\"propia\": true}").unwrap();
    let _partial = App::open(partial, None)
        .await
        .map_err(|(_, error)| error)
        .unwrap();
    assert_eq!(
        fs::read_to_string(partial_data.join("politica.json")).unwrap(),
        "{\"propia\": true}"
    );
    assert!(!partial_data.join("proveedores.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_server_owns_a_data_root_at_a_time() {
    let app = App::new().await;
    let second = bind(options(app.dir.path(), None)).await;
    assert!(matches!(second, Err(StartError::Locked)));

    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = occupied.local_addr().unwrap().port();
    let other = tempfile::tempdir().unwrap();
    let busy = bind(ServerOptions {
        port,
        ..options(other.path(), None)
    })
    .await;
    assert!(matches!(busy, Err(StartError::Port(refused)) if refused == port));
    let freed = App::open(other, None).await;
    assert!(freed.is_ok());

    let dir = app.close();
    assert!(App::open(dir, None).await.is_ok());
}
