mod launch;

use std::time::Duration;

use orq_engine::commands::awake::{self, AwakeRequest};
use orq_engine::commands::check::{self, CheckRequest};
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::quota::{self, QuotaRequest};
use orq_engine::commands::{capacity, models, plan, progress, provider, record, validate, wait};
use orq_engine::providers::ProviderIo;
use orq_engine::supervisor::power::KeepAwake;
use orq_engine::supervisor::process::SystemCommands;
use orq_engine::supervisor::worker::cancel as cancel_worker;
use serde_json::Value;

use crate::args::{
    AwakeArgs, CancelArgs, CapacityArgs, CheckArgs, Cli, LaunchArgs, LaunchWorkerArgs, ModelsArgs,
    ProgressArgs, ProviderAction, ProviderArgs, QuotaArgs, RecordArgs, WaitArgs,
};
use crate::context::read_json_argument;
use crate::error::CliError;
use crate::output::{print_diagnostic, print_json, print_json_line};

const CLOCK_CHECK: Duration = Duration::from_secs(30);

pub fn validate(context: &CommandContext) -> Result<(), CliError> {
    print_json(&validate::summary(context))
}

pub fn check(context: &CommandContext, args: &CheckArgs) -> Result<(), CliError> {
    print_json(&check::check(
        context,
        &io(),
        CheckRequest {
            orchestrator: args.orchestrator.as_deref(),
            capacity: args.capacity.as_deref(),
            catalog: args.catalog,
        },
    )?)
}

pub fn capacity(context: &CommandContext, args: &CapacityArgs) -> Result<(), CliError> {
    print_json(&capacity::start(
        context,
        &args.orchestrator_model,
        &args.capacity,
    )?)
}

pub fn quota(context: &CommandContext, args: &QuotaArgs) -> Result<(), CliError> {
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

pub fn models(context: &CommandContext, args: &ModelsArgs) -> Result<(), CliError> {
    print_json(&models::catalog(context, &io(), &args.provider)?)
}

pub fn command(context: &CommandContext, args: &LaunchArgs) -> Result<(), CliError> {
    launch::command(context, &io(), args)
}

pub fn launch(cli: &Cli, args: &LaunchWorkerArgs) -> Result<(), CliError> {
    launch::launch(cli, &io(), args)
}

pub fn cancel(args: &CancelArgs) -> Result<(), CliError> {
    print_json(
        &cancel_worker(&args.meta).map_err(|error| CliError::runtime(format!("error: {error}")))?,
    )
}

pub fn record(context: &CommandContext, args: &RecordArgs) -> Result<(), CliError> {
    let Value::Object(data) = read_json_argument(&args.data, "--datos")? else {
        return Err(CliError::runtime("error: --datos debe ser un objeto JSON"));
    };
    print_json(&record::record(context, args.kind.as_str(), data)?)
}

pub fn validate_plan(plan: &str) -> Result<(), CliError> {
    let validation = plan::validate(&read_json_argument(plan, "plan")?)?;
    print_json(&validation)?;
    if validation.errors.is_empty() {
        Ok(())
    } else {
        Err(CliError::exit(1))
    }
}

pub fn progress(context: &CommandContext, args: &ProgressArgs) -> Result<(), CliError> {
    let plan = read_json_argument(&args.plan, "plan")?;
    print_json(&progress::progress(context, &plan, &args.execution)?)
}

pub fn provider(context: &CommandContext, args: &ProviderArgs) -> Result<(), CliError> {
    let (id, enabled) = match &args.action {
        ProviderAction::Enable(args) => (&args.id, true),
        ProviderAction::Disable(args) => (&args.id, false),
    };
    print_json(&provider::set_enabled(context, id, enabled)?)
}

pub fn wait(args: &WaitArgs) -> Result<(), CliError> {
    let plan = wait::plan_wait(&args.until)?;
    if !args.check {
        let awake = KeepAwake::acquire()
            .inspect_err(|error| {
                print_diagnostic(&format!(
                    "aviso: no se pudo impedir la suspensión del equipo: {error}\n"
                ));
            })
            .ok();
        wait::wait_until(plan.target, CLOCK_CHECK);
        drop(awake);
    }
    print_json_line(&plan)
}

pub fn awake(context: &CommandContext, args: &AwakeArgs) -> Result<(), CliError> {
    context.release_lock();
    print_json_line(&awake::stay_awake(&AwakeRequest {
        root: &context.root,
        history: &context.files.history,
        execution: &args.execution,
        max: Duration::from_secs(u64::from(args.max_hours) * 3600),
        poll: CLOCK_CHECK,
    })?)
}

fn io() -> ProviderIo {
    SystemCommands::provider_io()
}
