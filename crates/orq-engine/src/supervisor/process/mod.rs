use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};

use process_wrap::tokio::ChildWrapper;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};

#[cfg(windows)]
use std::num::NonZeroU32;
#[cfg(windows)]
use std::os::windows::io::{AsHandle, BorrowedHandle, OwnedHandle};

mod executable;
mod files;
mod system;

pub use executable::{resolve_executable, validate_argv};
pub use files::{FileExit, FileProcess, StopReason, spawn_files};
pub use system::{CAPTURE_LIMIT, SystemCommands};

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env_set: Vec<(OsString, OsString)>,
    pub env_remove: Vec<OsString>,
}

impl CommandSpec {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            args: Vec::new(),
            cwd: None,
            env_set: Vec::new(),
            env_remove: Vec::new(),
        }
    }

    fn command(&self) -> io::Result<Command> {
        let (program, entry) = executable::launch_target(self)?;
        let mut command = Command::new(program);
        command.args(entry).args(&self.args);
        for key in &self.env_remove {
            command.env_remove(key);
        }
        command.envs(self.env_set.iter().map(|(key, value)| (key, value)));
        if let Some(cwd) = &self.cwd {
            command.current_dir(cwd);
        }
        Ok(command)
    }
}

struct OwnedChild(Box<dyn ChildWrapper>);

impl OwnedChild {
    fn stdin(&mut self) -> &mut Option<ChildStdin> {
        self.0.stdin()
    }

    fn stdout(&mut self) -> &mut Option<ChildStdout> {
        self.0.stdout()
    }

    fn stderr(&mut self) -> &mut Option<ChildStderr> {
        self.0.stderr()
    }

    async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.inner_mut().wait().await
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.start_kill();
    }
}

fn spawn_with_stdio(
    spec: &CommandSpec,
    stdin: Stdio,
    stdout: Stdio,
    stderr: Stdio,
) -> io::Result<OwnedChild> {
    use process_wrap::tokio as wrap;

    let mut command = spec.command()?;
    command.stdin(stdin).stdout(stdout).stderr(stderr);
    let program = command.get_program().to_owned();
    let mut wrapped = wrap::CommandWrap::with_new(program, |target| {
        *target = command.into();
    });
    #[cfg(windows)]
    wrapped
        .wrap(wrap::CreationFlags(
            windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
        ))
        .wrap(wrap::JobObject);
    #[cfg(unix)]
    wrapped.wrap(wrap::ProcessGroup::leader());
    wrapped.wrap(wrap::KillOnDrop).spawn().map(OwnedChild)
}

#[cfg(windows)]
pub fn pid_is_alive(pid: u32) -> bool {
    let Some(pid) = NonZeroU32::new(pid) else {
        return false;
    };
    match open_for_wait(pid) {
        Ok(process) => matches!(is_signaled(process.as_handle()), Ok(false)),
        Err(error) => error.kind() == io::ErrorKind::PermissionDenied,
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn open_for_wait(pid: NonZeroU32) -> io::Result<OwnedHandle> {
    use std::os::windows::io::HandleOrNull;

    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};

    let process = unsafe {
        HandleOrNull::from_raw_handle(OpenProcess(PROCESS_SYNCHRONIZE, FALSE, pid.get()))
    };
    OwnedHandle::try_from(process).map_err(|_| io::Error::last_os_error())
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn is_signaled(process: BorrowedHandle<'_>) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(windows))]
pub fn pid_is_alive(pid: u32) -> bool {
    pid != 0 && std::path::Path::new("/proc").join(pid.to_string()).exists()
}
