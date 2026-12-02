mod launch;

use orq_engine::commands::check::{self, CheckRequest};
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::quota::{self, QuotaRequest};
use orq_engine::commands::{capacity, models, plan, provider, record, validate};
use orq_engine::providers::ProviderIo;
use orq_engine::supervisor::process::SystemCommands;
use orq_engine::supervisor::worker::cancel;
use serde_json::Value;

use crate::args::{Cli, CliCommand, ProviderAction, QuotaArgs, RecordArgs};
use crate::context::{load_context, read_json_argument};
use crate::error::CliError;
use crate::output::print_json;

pub fn run(cli: &Cli) -> Result<(), CliError> {
    let context = load_context(cli)?;
    match &cli.command {
        CliCommand::Validate => print_json(&validate::summary(&context)),
        CliCommand::Check(args) => print_json(&check::check(
            &context,
            &io(),
            CheckRequest {
                orchestrator: args.orchestrator.as_deref(),
                capacity: args.capacity.as_deref(),
                catalog: args.catalog,
            },
        )?),
        CliCommand::Capacity(args) => print_json(&capacity::start(
            &context,
            &args.orchestrator_model,
            &args.capacity,
        )?),
        CliCommand::Quota(args) => read_quota(&context, args),
        CliCommand::Models(args) => print_json(&models::catalog(&context, &io(), &args.provider)?),
        CliCommand::Command(args) => launch::command(&context, &io(), args),
        CliCommand::Launch(args) => launch::launch(&context, &io(), args),
        CliCommand::Cancel(args) => print_json(
            &cancel(&args.meta).map_err(|error| CliError::runtime(format!("error: {error}")))?,
        ),
        CliCommand::Record(args) => register(&context, args),
        CliCommand::ValidatePlan(args) => validate_plan(&context, &args.plan),
        CliCommand::Provider(args) => {
            let (id, enabled) = match &args.action {
                ProviderAction::Enable(args) => (&args.id, true),
                ProviderAction::Disable(args) => (&args.id, false),
            };
            print_json(&provider::set_enabled(&context, id, enabled)?)
        }
        _ => Err(CliError::not_implemented()),
    }
}

fn io() -> ProviderIo {
    SystemCommands::provider_io()
}

fn read_quota(context: &CommandContext, args: &QuotaArgs) -> Result<(), CliError> {
    print_json(&quota::quota(
        context,
        &io(),
        QuotaRequest {
            provider: args.provider.as_deref(),
            budget: args.budget.as_deref(),
            remaining: args.remaining,
            source: args.source.as_deref(),
            time: args.time.as_deref(),
            capacity: args.capacity.as_deref(),
        },
    )?)
}

fn register(context: &CommandContext, args: &RecordArgs) -> Result<(), CliError> {
    let Value::Object(data) = read_json_argument(&args.data, "--datos")? else {
        return Err(CliError::runtime("error: --datos debe ser un objeto JSON"));
    };
    let kind = clap::ValueEnum::to_possible_value(&args.kind).expect("record kinds are named");
    print_json(&record::record(context, kind.get_name(), data)?)
}

fn validate_plan(context: &CommandContext, plan: &str) -> Result<(), CliError> {
    let outcome = plan::validate(context, &read_json_argument(plan, "plan")?)?;
    print_json(&outcome.validation)?;
    if let Some(warning) = &outcome.handoff_warning {
        eprintln!("{warning}");
    }
    if outcome.validation.errors.is_empty() {
        Ok(())
    } else {
        Err(CliError::exit(1))
    }
}
