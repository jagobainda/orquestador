use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};

use process_wrap::tokio::ChildWrapper;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};

mod executable;
mod files;
mod system;

pub use executable::{resolve_claude_executable, resolve_executable, validate_argv};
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

pub struct OwnedChild(Box<dyn ChildWrapper>);

impl OwnedChild {
    pub fn id(&self) -> Option<u32> {
        self.0.id()
    }

    pub fn stdin(&mut self) -> &mut Option<ChildStdin> {
        self.0.stdin()
    }

    pub fn stdout(&mut self) -> &mut Option<ChildStdout> {
        self.0.stdout()
    }

    pub fn stderr(&mut self) -> &mut Option<ChildStderr> {
        self.0.stderr()
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.inner_mut().wait().await
    }

    pub fn start_kill(&mut self) -> io::Result<()> {
        self.0.start_kill()
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.start_kill();
    }
}

pub fn spawn_piped(spec: &CommandSpec) -> io::Result<OwnedChild> {
    spawn_with_stdio(spec, Stdio::piped(), Stdio::piped(), Stdio::piped())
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
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    if pid == 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
}

#[cfg(not(windows))]
pub fn pid_is_alive(pid: u32) -> bool {
    pid != 0 && std::path::Path::new("/proc").join(pid.to_string()).exists()
}
