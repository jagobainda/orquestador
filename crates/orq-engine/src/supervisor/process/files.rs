use std::fs::File;
use std::io::{self, Write};
use std::process::{ExitStatus, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use process_wrap::std as wrap;

use super::CommandSpec;

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const TERMINATION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug)]
pub struct FileProcess {
    child: Box<dyn wrap::ChildWrapper>,
    stdin_writer: StdinWriter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Exited,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, Copy)]
pub struct FileExit {
    pub reason: StopReason,
    pub status: Option<ExitStatus>,
}

pub fn spawn_files(spec: &CommandSpec, stdout: File, stderr: File) -> io::Result<FileProcess> {
    let mut command = spec.command()?;
    command.stdin(Stdio::piped()).stdout(stdout).stderr(stderr);
    let mut wrapped = wrap::CommandWrap::from(command);
    #[cfg(windows)]
    wrapped
        .wrap(wrap::CreationFlags(
            windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
        ))
        .wrap(wrap::KillOnDrop)
        .wrap(wrap::JobObject);
    #[cfg(unix)]
    wrapped
        .wrap(wrap::ProcessGroup::leader())
        .wrap(wrap::KillOnDrop);
    Ok(FileProcess {
        child: wrapped.spawn()?,
        stdin_writer: StdinWriter::default(),
    })
}

impl FileProcess {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn write_stdin(&mut self, input: Vec<u8>) -> io::Result<()> {
        let Some(mut stdin) = self.child.stdin().take() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "stdin ya está cerrado",
            ));
        };
        if !input.is_empty() {
            let writer = thread::Builder::new().spawn(move || {
                let _ = stdin.write_all(&input);
            })?;
            self.stdin_writer.0 = Some(writer);
        }
        Ok(())
    }

    pub fn terminate_tree(&mut self) -> io::Result<()> {
        self.child.start_kill()
    }

    pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitStatus>> {
        let start = Instant::now();
        loop {
            let status = self.child.try_wait()?;
            let remaining = timeout.saturating_sub(start.elapsed());
            if status.is_some() || remaining.is_zero() {
                return Ok(status);
            }
            thread::sleep(remaining.min(POLL_INTERVAL));
        }
    }

    pub fn wait_until(
        mut self,
        deadline: Instant,
        mut cancelled: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<FileExit> {
        drop(self.child.stdin().take());
        let reason = loop {
            if let Some(status) = leader_status(self.child.as_mut())? {
                if self.child.try_wait()?.is_none() {
                    self.terminate_tree()?;
                    self.wait_timeout(TERMINATION_TIMEOUT)?;
                }
                return Ok(FileExit {
                    reason: StopReason::Exited,
                    status: Some(status),
                });
            }
            if cancelled()? {
                break StopReason::Cancelled;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break StopReason::TimedOut;
            }
            thread::sleep(remaining.min(POLL_INTERVAL));
        };
        self.terminate_tree()?;
        let status = self.wait_timeout(TERMINATION_TIMEOUT)?;
        Ok(FileExit { reason, status })
    }
}

#[derive(Debug, Default)]
struct StdinWriter(Option<JoinHandle<()>>);

impl Drop for StdinWriter {
    fn drop(&mut self) {
        if let Some(writer) = self.0.take() {
            let _ = writer.join();
        }
    }
}

#[cfg(windows)]
fn leader_status(child: &mut dyn wrap::ChildWrapper) -> io::Result<Option<ExitStatus>> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::ExitStatusExt;

    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

    let process = child
        .process_handle()
        .ok_or_else(|| io::Error::other("handle de proceso no disponible"))?;
    let handle = process.as_raw_handle();
    match unsafe { WaitForSingleObject(handle, 0) } {
        WAIT_OBJECT_0 => {
            let mut code = 0;
            if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(ExitStatus::from_raw(code)))
        }
        WAIT_TIMEOUT => Ok(None),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(unix)]
fn leader_status(child: &mut dyn wrap::ChildWrapper) -> io::Result<Option<ExitStatus>> {
    child.try_wait()
}
