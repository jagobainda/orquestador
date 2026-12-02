use std::env;
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Duration;

fn main() -> ExitCode {
    let path = env::current_exe().unwrap();
    let name = path.file_stem().unwrap();
    if env::var_os("PARITY_QUOTA_DEADLINE").is_some() && env::args().any(|arg| arg == "/usage") {
        thread::sleep(Duration::from_secs(64));
        return ExitCode::FAILURE;
    }
    let status = Command::new(env::var_os("PARITY_PYTHON").unwrap())
        .args(["-I", "-B", "-X", "utf8"])
        .arg(env::var_os("PARITY_PROTOCOL").unwrap())
        .arg(name)
        .args(env::args_os().skip(1))
        .status()
        .unwrap();
    ExitCode::from(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1))
}
