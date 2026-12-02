use std::fs;
use std::io::{self, Read};

use clap::ValueEnum;
use orq_core::selection::{FailedModel, SelectionError};
use orq_engine::commands::context::CommandContext;
use orq_engine::providers::REGISTRY;
use orq_engine::selection_queries::{self as queries, QueryError, SelectionRequest};
use orq_engine::store::config::ConfigStoreError;
use orq_engine::store::legacy::HistoryError;
use orq_engine::store::paths::{DataRoot, Overrides, PathEnv, PathError};
use serde::Serialize;
use serde_json::Value;

use crate::args::{Cli, CliCommand, HistoryArgs, ModelAction, ModelArgs, SelectArgs, StatsArgs};
use crate::error::CliError;
use crate::output::{print_json, print_text, table};

const STATS_COLUMNS: [&str; 13] = [
    "proveedor",
    "modelo",
    "version",
    "categoria",
    "tareas",
    "n_eff",
    "media",
    "lcb",
    "fiabilidad",
    "complejidad_media",
    "contradicciones",
    "fallos_operativos",
    "duracion_mediana_s",
];
const STATS_NOTE: &str = "media/lcb: puntuación 0-1 y cota inferior al 95 %. n_eff < min_muestras = evidencia insuficiente.";
const HISTORY_COLUMNS: [&str; 13] = [
    "id",
    "ejecucion_id",
    "tarea_id",
    "intento",
    "proveedor",
    "modelo",
    "esfuerzo",
    "estado",
    "causa_fallo",
    "exploracion",
    "confianza",
    "evaluaciones",
    "motivo",
];
const REGISTERED_COLUMNS: [&str; 7] = [
    "proveedor",
    "modelo",
    "version_modelo",
    "estado",
    "fecha",
    "origen",
    "motivo",
];
const PENDING_COLUMNS: [&str; 5] = ["ref", "version", "gama", "esfuerzo", "cuota"];

pub fn run(cli: &Cli) -> Result<(), CliError> {
    let context = load_context(cli)?;
    match &cli.command {
        CliCommand::Select(args) => select(&context, args),
        CliCommand::Stats(args) => stats(&context, args),
        CliCommand::History(args) => history(&context, args),
        CliCommand::Model(args) => model(&context, args),
        _ => Err(CliError::not_implemented()),
    }
}

pub fn load_context(cli: &Cli) -> Result<CommandContext, CliError> {
    let root = DataRoot::resolve(&PathEnv::current())?;
    let overrides = Overrides {
        config: cli.config.as_deref(),
        policy: cli.policy.as_deref(),
        db: cli.db.as_deref(),
    };
    Ok(CommandContext::load(&root, overrides, &REGISTRY)?)
}

pub fn read_json_argument(value: &str, flag: &str) -> Result<Value, CliError> {
    let text = if value == "-" {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map(|_| text)
    } else if value.trim_start().starts_with('{') {
        Ok(value.to_owned())
    } else {
        fs::read_to_string(value)
    }
    .map_err(|error| CliError::runtime(format!("error: no se pudo leer {flag}: {error}")))?;
    serde_json::from_str(&text)
        .map_err(|error| CliError::runtime(format!("error: JSON no válido en {flag}: {error}")))
}

fn select(context: &CommandContext, args: &SelectArgs) -> Result<(), CliError> {
    let Value::Object(mut task) = read_json_argument(&args.task, "--tarea")? else {
        return Err(CliError::runtime("error: --tarea debe ser un objeto JSON"));
    };
    if args.unsandboxed_authorized {
        task.insert("sin_sandbox_autorizado".into(), true.into());
    }
    let execution = args.execution.as_deref().filter(|id| !id.is_empty());
    if args.record && execution.is_none() {
        return Err(CliError::runtime("--registrar necesita --ejecucion"));
    }
    let failure = args
        .failure
        .as_deref()
        .filter(|failure| !failure.is_empty())
        .map(parse_failure)
        .transpose()?;
    let authors: Vec<String> = args
        .authors
        .iter()
        .flat_map(|authors| authors.split(','))
        .filter(|author| !author.is_empty())
        .map(str::to_owned)
        .collect();
    let excluded: Vec<String> = args
        .exclude
        .iter()
        .flat_map(|item| item.split(','))
        .map(str::trim)
        .filter(|reference| !reference.is_empty())
        .map(str::to_owned)
        .collect();
    let mut result = queries::select_task(
        context,
        SelectionRequest {
            task: &task,
            capacity: queries::read_capacity(args.capacity.as_deref())?,
            execution,
            authors: &authors,
            excluded: &excluded,
            failure: failure.as_ref(),
            exploration: !args.no_exploration,
            record: args.record,
        },
    )?;
    if !args.detail {
        result.compact_candidates();
    }
    print_json(&result)
}

fn parse_failure(failure: &str) -> Result<FailedModel, CliError> {
    let (reference, cause) = failure.rsplit_once(':').ok_or_else(|| {
        CliError::runtime("error: --fallo debe tener la forma proveedor/modelo:causa")
    })?;
    Ok(FailedModel {
        reference: reference.to_owned(),
        cause: cause.to_owned(),
    })
}

fn stats(context: &CommandContext, args: &StatsArgs) -> Result<(), CliError> {
    let rows = queries::model_statistics(
        context,
        args.provider.as_deref(),
        args.model.as_deref(),
        args.category.as_deref(),
    )?;
    if args.json {
        return print_json(&rows);
    }
    print_text(&format!(
        "{}\n\n{STATS_NOTE}",
        table(&rows, &STATS_COLUMNS)?
    ))
}

fn history(context: &CommandContext, args: &HistoryArgs) -> Result<(), CliError> {
    let recent = queries::recent_assignments(context, args.last)?;
    if args.json {
        return print_json(&recent.rows);
    }
    let mut text = table(&recent.rows, &HISTORY_COLUMNS)?;
    for warning in &recent.warnings {
        text.push_str(&format!("\n\nAVISO: {warning}"));
    }
    print_text(&text)
}

fn model(context: &CommandContext, args: &ModelArgs) -> Result<(), CliError> {
    match args.action {
        ModelAction::List => listing(
            &queries::registered_models(context)?,
            args.json,
            &REGISTERED_COLUMNS,
        ),
        ModelAction::Pending => {
            let capacity = queries::read_capacity(args.capacity.as_deref())?;
            let criticality = args
                .criticality
                .to_possible_value()
                .expect("criticality values are named");
            let rows = queries::pending(
                context,
                &capacity,
                criticality.get_name(),
                args.provider.as_deref(),
            )?;
            listing(&rows, args.json, &PENDING_COLUMNS)
        }
        ModelAction::Authorize => {
            let (provider, model) = model_reference(args)?;
            print_json(&queries::authorize_model(
                context,
                provider,
                model,
                args.reason.as_deref(),
            )?)
        }
        ModelAction::Ban => {
            let (provider, model) = model_reference(args)?;
            print_json(&queries::ban_model(
                context,
                provider,
                model,
                args.reason.as_deref(),
                args.version_only,
            )?)
        }
        ModelAction::Unban => {
            let (provider, model) = model_reference(args)?;
            print_json(&queries::unban_model(context, provider, model)?)
        }
    }
}

fn model_reference(args: &ModelArgs) -> Result<(&str, &str), CliError> {
    present(&args.provider)
        .zip(present(&args.model))
        .ok_or_else(|| CliError::runtime("--proveedor y --modelo son obligatorios"))
}

fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn listing(rows: &[impl Serialize], json: bool, columns: &[&str]) -> Result<(), CliError> {
    if json {
        print_json(&rows)
    } else {
        print_text(&table(rows, columns)?)
    }
}

impl From<PathError> for CliError {
    fn from(error: PathError) -> Self {
        Self::rejected(format!("error: {error}"))
    }
}

impl From<ConfigStoreError> for CliError {
    fn from(error: ConfigStoreError) -> Self {
        match error {
            ConfigStoreError::Invalid(error) => Self::rejected(error.to_string()),
            error => Self::runtime(format!("error: {error}")),
        }
    }
}

impl From<QueryError> for CliError {
    fn from(error: QueryError) -> Self {
        let message = format!("error: {error}");
        match error {
            QueryError::Selection(SelectionError::UnknownFailureCause { .. }) => {
                Self::runtime(error.to_string())
            }
            QueryError::History(HistoryError::Rejected(_) | HistoryError::MissingKey(_))
            | QueryError::Selection(SelectionError::MissingKey(_))
            | QueryError::Lookup(_)
            | QueryError::Rejected(_) => Self::rejected(message),
            _ => Self::runtime(message),
        }
    }
}
