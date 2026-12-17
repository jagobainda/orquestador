use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::providers::{AdapterError, ProcessSession, ProviderIo, SessionRequest};

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const CLOSE_GRACE: Duration = Duration::from_secs(5);

pub(super) struct AppServer {
    session: Box<dyn ProcessSession>,
    next_id: u64,
}

impl AppServer {
    pub(super) fn run<T>(
        executable: String,
        io: &ProviderIo,
        work: impl FnOnce(&mut Self) -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        let session = io.commands.spawn(&SessionRequest {
            executable,
            args: vec!["app-server".into()],
            stdin: true,
            merge_stderr: false,
        })?;
        let mut server = Self {
            session,
            next_id: 1,
        };
        let result = server.start().and_then(|()| work(&mut server));
        server.session.close(CLOSE_GRACE);
        result
    }

    fn start(&mut self) -> Result<(), AdapterError> {
        self.call(
            "initialize",
            Some(json!({"clientInfo": {"name": "orquestador-quota", "version": "1.0.0"}})),
        )?;
        self.send(&json!({"method": "initialized", "params": {}}))
    }

    fn send(&mut self, message: &Value) -> Result<(), AdapterError> {
        self.session.write(format!("{message}\n").as_bytes())
    }

    pub(super) fn call(
        &mut self,
        method: &str,
        params: Option<Value>,
    ) -> Result<Value, AdapterError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut message = json!({"id": id, "method": method});
        if let Some(params) = params {
            message["params"] = params;
        }
        self.send(&message)?;
        let deadline = Instant::now() + CALL_TIMEOUT;
        let unanswered = || AdapterError::Timeout(format!("app-server sin respuesta a {method}"));
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|remaining| !remaining.is_zero())
                .ok_or_else(unanswered)?;
            let line = match self.session.read_line(remaining) {
                Ok(Some(line)) => line,
                Ok(None) => {
                    return Err(AdapterError::Unavailable(
                        "app-server terminó antes de responder".into(),
                    ));
                }
                Err(AdapterError::Timeout(_)) => return Err(unanswered()),
                Err(error) => return Err(error),
            };
            let Ok(mut response) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if response["id"].as_u64() != Some(id) || response.get("method").is_some() {
                continue;
            }
            if let Some(error) = response.get("error") {
                return Err(AdapterError::Protocol(format!("{method}: {error}")));
            }
            return response.get_mut("result").map(Value::take).ok_or_else(|| {
                AdapterError::Protocol(format!("{method}: respuesta sin 'result' ni 'error'"))
            });
        }
    }
}
