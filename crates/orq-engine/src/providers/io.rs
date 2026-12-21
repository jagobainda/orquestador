use std::fs::File;
use std::io::Read;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::Connection;

use super::AdapterError;
use crate::store::open_immutable;
use crate::store::paths::user_home;

#[derive(Clone)]
pub struct ProviderIo {
    pub commands: Arc<dyn CommandRunner>,
    pub http: Arc<dyn LoopbackHttp>,
    pub files: Arc<dyn FileReader>,
    pub environment: Arc<dyn Environment>,
}

impl ProviderIo {
    pub fn system(commands: Arc<dyn CommandRunner>) -> Self {
        Self {
            commands,
            http: Arc::new(UreqLoopback),
            files: Arc::new(SystemFiles),
            environment: Arc::new(SystemEnvironment),
        }
    }
}

pub trait Environment: Send + Sync {
    fn var(&self, name: &str) -> Option<String>;
    fn home(&self) -> Option<PathBuf>;
    fn now(&self) -> DateTime<Utc>;
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, request: &CommandRequest) -> Result<CommandOutput, AdapterError>;
    fn spawn(&self, request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError>;
}

pub trait ProcessSession: Send {
    fn write(&mut self, bytes: &[u8]) -> Result<(), AdapterError>;
    fn read_line(&mut self, timeout: Duration) -> Result<Option<String>, AdapterError>;
    fn close(&mut self, grace: Duration);
}

pub trait LoopbackHttp: Send + Sync {
    fn get(&self, request: &HttpRequest) -> Result<Vec<u8>, AdapterError>;
    fn free_port(&self) -> Result<u16, AdapterError>;
}

pub trait FileReader: Send + Sync {
    fn read(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, AdapterError>;
    fn find(&self, root: &Path, pattern: &str, limit: usize) -> Result<Vec<PathBuf>, AdapterError>;
    fn exists(&self, path: &Path) -> bool;
    fn is_file(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    fn canonicalize(&self, path: &Path) -> Option<PathBuf>;
    fn open_immutable_sqlite(&self, path: &Path) -> Result<Connection, AdapterError>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandRequest {
    pub executable: String,
    pub args: Vec<String>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    pub executable: String,
    pub args: Vec<String>,
    pub stdin: bool,
    pub merge_stderr: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub port: u16,
    pub path: String,
    pub bearer: String,
    pub timeout: Duration,
}

pub struct SystemEnvironment;

impl Environment for SystemEnvironment {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn home(&self) -> Option<PathBuf> {
        user_home()
    }

    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

pub struct SystemFiles;

impl FileReader for SystemFiles {
    fn read(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, AdapterError> {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(max_bytes).read_to_end(&mut bytes))
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?;
        Ok(bytes)
    }

    fn find(&self, root: &Path, pattern: &str, limit: usize) -> Result<Vec<PathBuf>, AdapterError> {
        let root = root
            .to_str()
            .ok_or_else(|| AdapterError::InvalidRequest("ruta no UTF-8".into()))?;
        let paths = glob::glob(&format!("{}/{pattern}", glob::Pattern::escape(root)))
            .map_err(|error| AdapterError::InvalidRequest(error.to_string()))?;
        Ok(paths.filter_map(Result::ok).take(limit).collect())
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn canonicalize(&self, path: &Path) -> Option<PathBuf> {
        path.canonicalize().ok()
    }

    fn open_immutable_sqlite(&self, path: &Path) -> Result<Connection, AdapterError> {
        open_immutable(path).map_err(|error| AdapterError::Unavailable(error.to_string()))
    }
}

pub struct UreqLoopback;

impl LoopbackHttp for UreqLoopback {
    fn get(&self, request: &HttpRequest) -> Result<Vec<u8>, AdapterError> {
        if !request.path.starts_with('/') {
            return Err(AdapterError::InvalidRequest(format!(
                "ruta HTTP local no válida: {}",
                request.path
            )));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(request.timeout))
            .build()
            .into();
        let mut response = agent
            .get(format!("http://127.0.0.1:{}{}", request.port, request.path))
            .header("Authorization", format!("Bearer {}", request.bearer))
            .header("Accept", "application/json")
            .call()
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?;
        if response.status().is_redirection() {
            return Err(AdapterError::Unavailable(format!(
                "redirección HTTP no permitida: {}",
                response.status()
            )));
        }
        response
            .body_mut()
            .read_to_vec()
            .map_err(|error| AdapterError::Unavailable(error.to_string()))
    }

    fn free_port(&self) -> Result<u16, AdapterError> {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.local_addr())
            .map(|address| address.port())
            .map_err(|error| AdapterError::Unavailable(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpStream;
    use std::thread::JoinHandle;
    use std::time::Instant;

    use super::*;

    const SERVER_WAIT: Duration = Duration::from_secs(5);

    fn serve_once(listener: TcpListener, response: &[u8]) -> JoinHandle<String> {
        listener.set_nonblocking(true).unwrap();
        let response = response.to_vec();
        std::thread::spawn(move || {
            let deadline = Instant::now() + SERVER_WAIT;
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "sin conexión entrante");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(SERVER_WAIT)).unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                assert_ne!(read, 0, "EOF antes de completar la cabecera");
                request.extend_from_slice(&buffer[..read]);
            }
            stream.write_all(&response).unwrap();
            String::from_utf8(request).unwrap().to_lowercase()
        })
    }

    #[test]
    fn loopback_fixture_fails_on_eof_before_the_header() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = serve_once(listener, b"");
        TcpStream::connect(address).unwrap();
        assert!(server.join().is_err());
    }

    #[test]
    fn provider_contract_loopback_http_refuses_redirects() {
        let first = TcpListener::bind("127.0.0.1:0").unwrap();
        let second = TcpListener::bind("127.0.0.1:0").unwrap();
        second.set_nonblocking(true).unwrap();
        let port = first.local_addr().unwrap().port();
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{}/api/v1/models\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            second.local_addr().unwrap()
        );
        let server = serve_once(first, redirect.as_bytes());
        let result = UreqLoopback.get(&HttpRequest {
            port,
            path: "/api/v1/usages".into(),
            bearer: "secreto".into(),
            timeout: SERVER_WAIT,
        });
        assert_eq!(
            result,
            Err(AdapterError::Unavailable(
                "redirección HTTP no permitida: 302 Found".into()
            ))
        );
        assert!(server.join().unwrap().starts_with("get /api/v1/usages "));
        assert_eq!(second.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn provider_contract_system_files_escape_the_root_and_bound_reads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("perfil [1]");
        let session = root.join("sessions").join("w").join("s-1");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("wire.jsonl"), "0123456789").unwrap();
        let found = SystemFiles
            .find(&root, "sessions/*/s-1/wire.jsonl", 5)
            .unwrap();
        assert_eq!(found, [session.join("wire.jsonl")]);
        assert_eq!(SystemFiles.read(&found[0], 4).unwrap(), b"0123");
        assert!(matches!(
            SystemFiles.read(&root.join("ausente"), 4),
            Err(AdapterError::Unavailable(_))
        ));
    }

    #[test]
    fn provider_contract_loopback_http_sends_bearer_to_local_path_only() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = serve_once(
            listener,
            b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"code\":0}\n",
        );
        let request = |path: &str| HttpRequest {
            port,
            path: path.into(),
            bearer: "secreto".into(),
            timeout: Duration::from_secs(5),
        };
        assert!(matches!(
            UreqLoopback.get(&request("@ejemplo.com/")),
            Err(AdapterError::InvalidRequest(_))
        ));
        assert_eq!(
            UreqLoopback.get(&request("/api/v1/models")).unwrap(),
            b"{\"code\":0}\n"
        );
        let received = server.join().unwrap();
        assert!(
            received.starts_with("get /api/v1/models http/1.1\r\n"),
            "{received}"
        );
        assert!(
            received.contains("\r\nauthorization: bearer secreto\r\n"),
            "{received}"
        );
        assert!(
            received.contains(&format!("\r\nhost: 127.0.0.1:{port}\r\n")),
            "{received}"
        );
        assert_ne!(UreqLoopback.free_port().unwrap(), 0);
    }
}
