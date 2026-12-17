use std::process::ExitCode;

use orq_cli::args;
use orq_cli::error::usage_message;
use orq_core::secrets::redact_secrets;

fn main() -> ExitCode {
    let (code, diagnostic) = match args::parse_from(std::env::args_os()) {
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return exit_code(error.exit_code());
        }
        Err(error) => (error.exit_code(), usage_message(&error)),
        Ok(cli) => match orq_cli::run(&cli) {
            Ok(()) => return ExitCode::SUCCESS,
            Err(error) if error.message.is_empty() => return ExitCode::from(error.code),
            Err(error) => (i32::from(error.code), format!("{error}\n")),
        },
    };
    eprint!("{}", redact_secrets(&diagnostic));
    exit_code(code)
}

fn exit_code(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(2))
}
