use std::path::PathBuf;

use clap::ValueEnum;
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::launch::{self, LaunchOptions, WorkerOptions};
use orq_engine::providers::ProviderIo;

use crate::args::{LaunchArgs, LaunchWorkerArgs};
use crate::error::CliError;
use crate::output::print_json;

pub(super) fn command(
    context: &CommandContext,
    io: &ProviderIo,
    args: &LaunchArgs,
) -> Result<(), CliError> {
    let role = role(args);
    print_json(&launch::command(
        context,
        io,
        &options(args, role.get_name(), &[]),
    )?)
}

pub(super) fn launch(
    context: &CommandContext,
    io: &ProviderIo,
    args: &LaunchWorkerArgs,
) -> Result<(), CliError> {
    let role = role(&args.launch);
    let outcome = launch::launch(
        context,
        io,
        &options(&args.launch, role.get_name(), &args.briefs),
        WorkerOptions {
            meta: &args.meta,
            timeout: args.timeout,
            assignment: args.assignment,
        },
    )?;
    print_json(&outcome.meta)?;
    for warning in [&outcome.handoff_warning, &outcome.history_warning]
        .into_iter()
        .flatten()
    {
        eprintln!("{warning}");
    }
    if outcome.completed() {
        Ok(())
    } else {
        Err(CliError::exit(1))
    }
}

fn role(args: &LaunchArgs) -> clap::builder::PossibleValue {
    args.role.to_possible_value().expect("roles are named")
}

fn options<'a>(args: &'a LaunchArgs, role: &'a str, briefs: &'a [PathBuf]) -> LaunchOptions<'a> {
    LaunchOptions {
        provider: &args.provider,
        model: &args.model,
        role,
        orchestrator: args.orchestrator.as_deref(),
        repo: &args.repo,
        scratch: args.scratch.as_deref(),
        report: args.output.as_deref(),
        brief_ref: args.brief_ref.as_deref(),
        extra_dirs: &args.add_dirs,
        read_only: args.read_only,
        unsandboxed_authorized: args.unsandboxed_authorized,
        briefs,
    }
}
