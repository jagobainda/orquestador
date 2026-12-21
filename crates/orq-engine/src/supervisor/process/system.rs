use std::io;
use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::mpsc;

use super::{CommandSpec, OwnedChild, spawn_with_stdio};
use crate::providers::{
    AdapterError, CommandOutput, CommandRequest, CommandRunner, ProcessSession, ProviderIo,
    RECORD_LIMIT, SessionRequest,
};

#[cfg(unix)]
use std::os::fd::OwnedFd as OwnedPipe;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedPipe;

pub const CAPTURE_LIMIT: u64 = 4 * 1024 * 1024;

static RUNTIME: LazyLock<io::Result<Runtime>> = LazyLock::new(|| {
    Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("orq-process")
        .enable_all()
        .build()
});

#[derive(Debug, Default)]
pub struct SystemCommands;

impl SystemCommands {
    pub fn provider_io() -> ProviderIo {
        ProviderIo::system(Arc::new(Self))
    }
}

impl CommandRunner for SystemCommands {
    fn run(&self, request: &CommandRequest) -> Result<CommandOutput, AdapterError> {
        runtime()?.block_on(async {
            let mut spec = command_spec(&request.executable, &request.args);
            spec.cwd.clone_from(&request.cwd);
            spec.env_set = request
                .env
                .iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect();
            let mut child = spawn_with_stdio(
                &spec,
                stdin_mode(request.stdin.is_some()),
                Stdio::piped(),
                Stdio::piped(),
            )
            .map_err(adapter_error)?;
            let stdin = child.stdin().take();
            let stdout = child.stdout().take().expect("stdout en tubería");
            let stderr = child.stderr().take().expect("stderr en tubería");
            let (status, stdout, stderr, ()) = tokio::time::timeout(request.timeout, async {
                tokio::try_join!(
                    child.wait(),
                    capture(stdout),
                    capture(stderr),
                    send_input(stdin, request.stdin.as_deref()),
                )
            })
            .await
            .map_err(|_| timed_out(request.timeout))?
            .map_err(adapter_error)?;
            Ok(CommandOutput {
                exit_code: status.code(),
                stdout,
                stderr,
            })
        })
    }

    fn spawn(&self, request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
        let runtime = runtime()?;
        let _context = runtime.enter();
        let (stdout, stderr, merged) = output_pipes(request.merge_stderr).map_err(adapter_error)?;
        let mut child = spawn_with_stdio(
            &command_spec(&request.executable, &request.args),
            stdin_mode(request.stdin),
            stdout,
            stderr,
        )
        .map_err(adapter_error)?;
        let output = merged.unwrap_or_else(|| child.stdout().take().expect("stdout en tubería"));
        let (sender, lines) = mpsc::unbounded_channel();
        runtime.spawn(forward_lines(output, sender));
        Ok(Box::new(SystemSession(Some(Session {
            runtime,
            stdin: child.stdin().take(),
            child,
            lines,
        }))))
    }
}

struct SystemSession(Option<Session>);

struct Session {
    runtime: &'static Runtime,
    child: OwnedChild,
    stdin: Option<ChildStdin>,
    lines: mpsc::UnboundedReceiver<String>,
}

impl ProcessSession for SystemSession {
    fn write(&mut self, bytes: &[u8]) -> Result<(), AdapterError> {
        let session = self.0.as_mut().ok_or_else(closed_stdin)?;
        let stdin = session.stdin.as_mut().ok_or_else(closed_stdin)?;
        session
            .runtime
            .block_on(write_all(stdin, bytes))
            .map_err(adapter_error)
    }

    fn read_line(&mut self, timeout: Duration) -> Result<Option<String>, AdapterError> {
        let Some(session) = &mut self.0 else {
            return Ok(None);
        };
        session
            .runtime
            .block_on(async { tokio::time::timeout(timeout, session.lines.recv()).await })
            .map_err(|_| timed_out(timeout))
    }

    fn close(&mut self, grace: Duration) {
        if let Some(mut session) = self.0.take() {
            session.stdin = None;
            let _ = session
                .runtime
                .block_on(async { tokio::time::timeout(grace, session.child.wait()).await });
        }
    }
}

fn runtime() -> Result<&'static Runtime, AdapterError> {
    RUNTIME
        .as_ref()
        .map_err(|error| AdapterError::Unavailable(error.to_string()))
}

fn command_spec(executable: &str, args: &[String]) -> CommandSpec {
    let mut spec = CommandSpec::new(executable);
    spec.args = args.to_vec();
    spec
}

fn stdin_mode(piped: bool) -> Stdio {
    if piped { Stdio::piped() } else { Stdio::null() }
}

fn output_pipes(merge_stderr: bool) -> io::Result<(Stdio, Stdio, Option<ChildStdout>)> {
    if !merge_stderr {
        return Ok((Stdio::piped(), Stdio::null(), None));
    }
    let (reader, writer) = io::pipe()?;
    let stderr = writer.try_clone()?;
    let reader = ChildStdout::from_std(std::process::ChildStdout::from(OwnedPipe::from(reader)))?;
    Ok((writer.into(), stderr.into(), Some(reader)))
}

async fn capture(mut pipe: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut pipe)
        .take(CAPTURE_LIMIT)
        .read_to_end(&mut bytes)
        .await?;
    tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
    Ok(bytes)
}

async fn send_input(stdin: Option<ChildStdin>, input: Option<&[u8]>) -> io::Result<()> {
    let (Some(mut stdin), Some(input)) = (stdin, input) else {
        return Ok(());
    };
    match write_all(&mut stdin, input).await {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        sent => sent,
    }
}

async fn write_all(stdin: &mut ChildStdin, bytes: &[u8]) -> io::Result<()> {
    stdin.write_all(bytes).await?;
    stdin.flush().await
}

async fn forward_lines(output: ChildStdout, lines: mpsc::UnboundedSender<String>) {
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    let mut overlong = false;
    while let Ok(buffer) = reader.fill_buf().await {
        if buffer.is_empty() {
            if !overlong && !line.is_empty() {
                send_line(&lines, &line);
            }
            return;
        }
        let newline = buffer.iter().position(|&byte| byte == b'\n');
        let piece = &buffer[..newline.unwrap_or(buffer.len())];
        overlong |= line.len() + piece.len() > RECORD_LIMIT;
        if overlong {
            line.clear();
        } else {
            line.extend_from_slice(piece);
        }
        let consumed = piece.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            if !overlong && !send_line(&lines, &line) {
                return;
            }
            line.clear();
            overlong = false;
        }
    }
}

fn send_line(lines: &mpsc::UnboundedSender<String>, line: &[u8]) -> bool {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    lines
        .send(String::from_utf8_lossy(line).into_owned())
        .is_ok()
}

fn adapter_error(error: io::Error) -> AdapterError {
    match error.kind() {
        io::ErrorKind::InvalidInput => AdapterError::InvalidRequest(error.to_string()),
        _ => AdapterError::Unavailable(error.to_string()),
    }
}

fn timed_out(timeout: Duration) -> AdapterError {
    AdapterError::Timeout(format!("sin respuesta en {} s", timeout.as_secs()))
}

fn closed_stdin() -> AdapterError {
    AdapterError::Unavailable("stdin ya está cerrado".into())
}
