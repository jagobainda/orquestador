use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::header::{HOST, ORIGIN};
use axum::http::{Request, StatusCode};
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_server::{ServerOptions, StartError, bind};
use tower::ServiceExt;

use crate::{App, WAIT, data_dir, options};

const BINARY: &str = env!("CARGO_BIN_EXE_orq-server");
const PORT_ENV: &str = "ORQ_PORT";
const DEFAULT_PORT: u16 = 4317;
const LOCKED: &str =
    "Otra instancia de Orquestador Desktop ya usa esta carpeta de datos. Usa la instancia abierta.";

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn as_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("child guard still owns child")
    }

    fn into_inner(mut self) -> Child {
        self.0.take().expect("child guard still owns child")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct Launched {
    _child: ChildGuard,
    port: u16,
    path: String,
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
    let mut child = ChildGuard::new(command.spawn().unwrap());
    let mut stdout = BufReader::new(child.as_mut().stdout.take().unwrap());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = stdout.read_line(&mut line);
        let _ = sender.send(line);
    });
    let Ok(line) = receiver.recv_timeout(WAIT) else {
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
        _child: child,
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
    let mut child = ChildGuard::new(command.spawn().unwrap());
    let deadline = Instant::now() + WAIT;
    while child.as_mut().try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            panic!("the server kept running instead of refusing to start");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let output = child.into_inner().wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    output
}

#[cfg(windows)]
fn non_utf8_os_string() -> OsString {
    use std::os::windows::ffi::OsStringExt;

    OsString::from_wide(&[0xD800])
}

#[cfg(unix)]
fn non_utf8_os_string() -> OsString {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    OsStr::from_bytes(&[0xFF]).to_os_string()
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
            .contains("location: /#session=")
    );
    assert!(exchange(launched.port, &launched.path).starts_with("HTTP/1.1 401 "));
    assert_eq!(
        fs::read_to_string(data.join("proveedores.json")).unwrap(),
        DEFAULT_PROVIDERS
    );
    assert!(data.join("server.lock").is_file());

    for second in [
        refused(server(&data).args(["--port", "0"]), 1),
        refused(&mut server(&data), 1),
    ] {
        assert_eq!(String::from_utf8_lossy(&second.stderr).trim_end(), LOCKED);
    }

    let other = dir.path().join("otros");
    let busy_port = launched.port.to_string();
    for busy in [
        refused(server(&other).args(["--port", &busy_port]), 1),
        refused(server(&other).env(PORT_ENV, &busy_port), 1),
    ] {
        let diagnostic = String::from_utf8_lossy(&busy.stderr).into_owned();
        assert!(
            diagnostic.contains(&format!("puerto {busy_port}")),
            "{diagnostic}"
        );
    }
    drop(launched);

    let mut by_environment = server(&data);
    by_environment.env(PORT_ENV, "0");
    let relaunched = launch(by_environment);
    assert!(exchange(relaunched.port, &relaunched.path).starts_with("HTTP/1.1 303 "));
}

#[test]
fn binary_without_a_port_falls_back_to_a_free_one_when_the_default_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let occupant = TcpListener::bind((Ipv4Addr::LOCALHOST, DEFAULT_PORT));
    let launched = launch(server(&dir.path().join("datos")));
    if occupant.is_ok() {
        assert_ne!(launched.port, DEFAULT_PORT);
    }
    assert!(exchange(launched.port, &launched.path).starts_with("HTTP/1.1 303 "));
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
    refused(server(&data).env(PORT_ENV, non_utf8_os_string()), 2);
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
    let reopened = App::open(dir).await.map_err(|(_, error)| error).unwrap();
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
    let _partial = App::open(partial)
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
    let second = bind(options(app.dir.path())).await;
    assert!(matches!(second, Err(StartError::Locked)));

    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = occupied.local_addr().unwrap().port();
    let other = tempfile::tempdir().unwrap();
    let busy = bind(ServerOptions {
        port,
        ..options(other.path())
    })
    .await;
    assert!(matches!(busy, Err(StartError::Port(refused)) if refused == port));
    let fallback = bind(ServerOptions {
        port,
        fall_back_to_free_port: true,
        ..options(other.path())
    })
    .await
    .unwrap();
    assert_ne!(fallback.port(), port);
    assert!(
        fallback
            .launch_url()
            .starts_with(&format!("http://127.0.0.1:{}/auth?token=", fallback.port()))
    );
    let bound = format!("127.0.0.1:{}", fallback.port());
    let original = format!("127.0.0.1:{port}");
    for (host, origin, status) in [
        (&original, None, StatusCode::MISDIRECTED_REQUEST),
        (&bound, Some(&original), StatusCode::FORBIDDEN),
        (&bound, Some(&bound), StatusCode::UNAUTHORIZED),
    ] {
        let mut request = Request::get("/api/v1/providers").header(HOST, host);
        if let Some(origin) = origin {
            request = request.header(ORIGIN, format!("http://{origin}"));
        }
        let response = fallback
            .router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{host} {origin:?}");
    }
    drop(fallback);
    let freed = App::open(other).await;
    assert!(freed.is_ok());

    let dir = app.close();
    assert!(App::open(dir).await.is_ok());
}
