use std::process::ExitCode;

use orq_cli::args::{self, CliCommand};
use orq_cli::error::usage_message;
use orq_cli::{commands, migrate, selection};

fn main() -> ExitCode {
    let cli = match args::parse_from(std::env::args_os()) {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code();
            if error.use_stderr() {
                eprint!("{}", usage_message(&error));
            } else {
                let _ = error.print();
            }
            return ExitCode::from(u8::try_from(code).unwrap_or(2));
        }
    };
    let result = match &cli.command {
        CliCommand::Select(_)
        | CliCommand::Stats(_)
        | CliCommand::History(_)
        | CliCommand::Metrics(_)
        | CliCommand::Model(_) => selection::run(&cli),
        CliCommand::Migrate(migrate_args) => migrate::run(&cli, migrate_args),
        _ => commands::run(&cli),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !error.message.is_empty() {
                eprintln!("{error}");
            }
            ExitCode::from(error.code)
        }
    }
}
