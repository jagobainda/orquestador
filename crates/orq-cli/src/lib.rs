pub mod args;
pub mod commands;
pub mod context;
pub mod error;
pub mod output;
pub mod selection;

use crate::args::{Cli, CliCommand};
use crate::context::load_context;
use crate::error::CliError;

pub fn run(cli: &Cli) -> Result<(), CliError> {
    match &cli.command {
        CliCommand::Launch(args) => commands::launch(cli, args),
        CliCommand::Validate => commands::validate(&load_context(cli)?),
        CliCommand::Check(args) => commands::check(&load_context(cli)?, args),
        CliCommand::Capacity(args) => commands::capacity(&load_context(cli)?, args),
        CliCommand::Quota(args) => commands::quota(&load_context(cli)?, args),
        CliCommand::Models(args) => commands::models(&load_context(cli)?, args),
        CliCommand::Command(args) => commands::command(&load_context(cli)?, args),
        CliCommand::Cancel(args) => {
            let _context = load_context(cli)?;
            commands::cancel(args)
        }
        CliCommand::Record(args) => commands::record(&load_context(cli)?, args),
        CliCommand::ValidatePlan(args) => {
            let _context = load_context(cli)?;
            commands::validate_plan(&args.plan)
        }
        CliCommand::Progress(args) => commands::progress(&load_context(cli)?, args),
        CliCommand::Provider(args) => commands::provider(&load_context(cli)?, args),
        CliCommand::Select(args) => selection::select(&load_context(cli)?, args),
        CliCommand::Stats(args) => selection::stats(&load_context(cli)?, args),
        CliCommand::History(args) => selection::history(&load_context(cli)?, args),
        CliCommand::Metrics(args) => selection::metrics(&load_context(cli)?, args),
        CliCommand::Model(args) => selection::model(&load_context(cli)?, args),
        CliCommand::Wait(args) => commands::wait(args),
        CliCommand::Awake(args) => commands::awake(&load_context(cli)?, args),
    }
}
