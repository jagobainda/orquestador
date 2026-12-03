use orq_core::python::python_text;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::Value;

use crate::providers::{AdapterError, HttpRequest, ProcessSession, ProviderIo, SessionRequest};

const TIMEOUT: Duration = Duration::from_secs(30);
const NO_TOKEN: &str = "kimi web no arrancó o no mostró su token";

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Token:\s+(\S+)").unwrap());

pub(super) fn free_port() -> Result<u16, AdapterError> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| AdapterError::Unavailable(error.to_string()))
}

pub(super) fn get(
    executable: String,
    port: u16,
    io: &ProviderIo,
    path: &str,
) -> Result<Value, AdapterError> {
    query(start(executable, port, io)?, port, io, path)
}

pub(super) fn start(
    executable: String,
    port: u16,
    io: &ProviderIo,
) -> Result<Box<dyn ProcessSession>, AdapterError> {
    io.commands.spawn(&SessionRequest {
        executable,
        args: ["web", "--no-open", "--port", &port.to_string()]
            .map(str::to_owned)
            .to_vec(),
        stdin: false,
        merge_stderr: true,
    })
}

pub(super) fn query(
    mut session: Box<dyn ProcessSession>,
    port: u16,
    io: &ProviderIo,
    path: &str,
) -> Result<Value, AdapterError> {
    let result = token(session.as_mut()).and_then(|bearer| {
        io.http.get(&HttpRequest {
            port,
            path: path.into(),
            bearer,
            timeout: TIMEOUT,
        })
    });
    session.close(Duration::ZERO);
    data(&result?, path)
}

fn token(session: &mut dyn ProcessSession) -> Result<String, AdapterError> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| AdapterError::Timeout(NO_TOKEN.into()))?;
        match session.read_line(remaining) {
            Ok(Some(line)) => {
                if let Some(token) = TOKEN.captures(&line) {
                    return Ok(token[1].to_owned());
                }
            }
            Ok(None) => return Err(AdapterError::Unavailable(NO_TOKEN.into())),
            Err(AdapterError::Timeout(_)) => return Err(AdapterError::Timeout(NO_TOKEN.into())),
            Err(error) => return Err(error),
        }
    }
}

fn data(body: &[u8], path: &str) -> Result<Value, AdapterError> {
    let mut response: Value =
        serde_json::from_slice(body).map_err(|error| AdapterError::Protocol(error.to_string()))?;
    let data = response
        .get_mut("data")
        .map(Value::take)
        .unwrap_or_default();
    if data.is_object() && response["code"] == 0 {
        Ok(data)
    } else {
        Err(AdapterError::Protocol(format!(
            "kimi web {path}: respuesta no satisfactoria ({})",
            python_text(&response["msg"])
        )))
    }
}
