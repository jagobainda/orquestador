use std::io::{self, Write};
use std::path::{Path, PathBuf};

use clap::ValueEnum;
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::launch::{self, LaunchOptions, WorkerOptions};
use orq_engine::providers::{Brief, ProviderIo};
use orq_engine::supervisor::worker::ProgressSink;

use crate::args::{Cli, LaunchArgs, LaunchWorkerArgs};
use crate::context::{load_context, read_stdin};
use crate::error::CliError;
use crate::output::print_json;

const STDIN_BRIEF: &str = "-";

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

pub(super) fn launch(cli: &Cli, io: &ProviderIo, args: &LaunchWorkerArgs) -> Result<(), CliError> {
    let briefs = briefs(&args.briefs)?;
    let context = load_context(cli)?;
    let role = role(&args.launch);
    let progress = |line: &str| {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "{line}");
        let _ = stderr.flush();
    };
    let outcome = launch::launch(
        &context,
        io,
        &options(&args.launch, role.get_name(), &briefs),
        WorkerOptions {
            meta: &args.meta,
            timeout: args.timeout,
            assignment: args.assignment,
            progress: args.progress.then_some(&progress as ProgressSink),
        },
    )?;
    print_json(&outcome.meta)?;
    if let Some(warning) = &outcome.history_warning {
        eprintln!("{warning}");
    }
    if outcome.completed() {
        Ok(())
    } else {
        Err(CliError::exit(1))
    }
}

fn briefs(paths: &[PathBuf]) -> Result<Vec<Brief>, CliError> {
    let stdin = Path::new(STDIN_BRIEF);
    if paths.iter().filter(|path| *path == stdin).count() > 1 {
        return Err(CliError::rejected(
            "error: --brief - solo puede aparecer una vez",
        ));
    }
    paths
        .iter()
        .map(|path| {
            if path == stdin {
                read_stdin("--brief -").map(Brief::Text)
            } else {
                Ok(Brief::File(path.clone()))
            }
        })
        .collect()
}

fn role(args: &LaunchArgs) -> clap::builder::PossibleValue {
    args.role.to_possible_value().expect("roles are named")
}

fn options<'a>(args: &'a LaunchArgs, role: &'a str, briefs: &'a [Brief]) -> LaunchOptions<'a> {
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
