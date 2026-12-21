use std::path::{Path, PathBuf};

use orq_core::config::{
    Integration, Policy, Provider, find_model, find_provider, prohibition, resolve_effort,
};
use orq_core::projection::WorkerRole;
use orq_core::selection::{NightCandidate, resolve_integration};
use serde_json::{Map, Value, json};

use super::CommandError;
use super::context::CommandContext;
use super::night::{reject_night_launch, reserve_night_launch};
use crate::providers::{
    Brief, LaunchRequest, LaunchSpec, ProcessSpec, ProviderAdapter, ProviderIo, StdinKind,
};
use crate::supervisor::process::resolve_executable;
use crate::supervisor::worker::{self, Assignment, LaunchOutcome, ProgressSink, WorkerLaunch};

const READ_ONLY_ROLES: [&str; 2] = ["revision", "exploracion"];

pub struct LaunchOptions<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub role: &'a str,
    pub orchestrator: Option<&'a str>,
    pub repo: &'a Path,
    pub scratch: Option<&'a Path>,
    pub report: Option<&'a Path>,
    pub brief_ref: Option<&'a Path>,
    pub extra_dirs: &'a [PathBuf],
    pub read_only: bool,
    pub unsandboxed_authorized: bool,
    pub assignment: Option<i64>,
    pub briefs: &'a [Brief],
}

pub struct WorkerOptions<'a> {
    pub meta: &'a Path,
    pub timeout: Option<i64>,
    pub progress: Option<ProgressSink<'a>>,
}

struct Prepared<'a> {
    provider: &'a Provider,
    integration: &'a Integration,
    adapter: &'a dyn ProviderAdapter,
    request: LaunchRequest,
}

pub fn command(
    context: &CommandContext,
    io: &ProviderIo,
    options: &LaunchOptions<'_>,
) -> Result<Value, CommandError> {
    let prepared = prepare(context, options)?;
    match prepared
        .adapter
        .command(prepared.integration, &prepared.request, io)?
    {
        LaunchSpec::Native(spec) => Ok(serde_json::to_value(spec)?),
        LaunchSpec::Process(spec) => {
            let executable = resolve_executable(&spec.executable)
                .map_err(|error| CommandError::Rejected(error.to_string()))?;
            let mut argv = vec![executable.display().to_string()];
            argv.extend(spec.args.iter().cloned());
            let environment: Map<String, Value> = spec
                .env
                .iter()
                .map(|(key, value)| (key.clone(), value.as_str().into()))
                .collect();
            Ok(json!({"argv": argv, "entorno": environment, "stdin": stdin_label(&spec)}))
        }
    }
}

pub fn launch(
    context: &CommandContext,
    io: &ProviderIo,
    options: &LaunchOptions<'_>,
    worker: WorkerOptions<'_>,
) -> Result<LaunchOutcome, CommandError> {
    if let Some(id) = options.assignment {
        reserve_night_launch(context, id)?;
    }
    let (prepared, timeout_s) = ready(context, options, worker.timeout).inspect_err(|_| {
        if let Some(id) = options.assignment {
            close_unstarted(context, id);
        }
    })?;
    let causes = context.escalation_causes();
    let assignment = options.assignment.map(|id| Assignment {
        id,
        history: &context.files.history,
        causes: &causes,
    });
    context.release_lock();
    Ok(worker::launch(WorkerLaunch {
        adapter: prepared.adapter,
        integration: prepared.integration,
        io,
        provider: &prepared.provider.id,
        request: prepared.request,
        meta: worker.meta.to_path_buf(),
        timeout_s,
        assignment,
        data_root: &context.root,
        progress: worker.progress,
    })?)
}

fn close_unstarted(context: &CommandContext, id: i64) {
    let causes = context.escalation_causes();
    let assignment = Assignment {
        id,
        history: &context.files.history,
        causes: &causes,
    };
    let _ = worker::close_unstarted(&assignment, &context.root);
}

fn ready<'a>(
    context: &'a CommandContext,
    options: &LaunchOptions<'_>,
    timeout: Option<i64>,
) -> Result<(Prepared<'a>, i64), CommandError> {
    let prepared = prepare(context, options)?;
    let timeout_s = match timeout.filter(|&timeout| timeout != 0) {
        Some(timeout) => timeout,
        None => prepared
            .provider
            .timeouts_seconds
            .get(options.role)
            .and_then(|&timeout| i64::try_from(timeout).ok())
            .ok_or_else(|| CommandError::Rejected(format!("'{}'", options.role)))?,
    };
    Ok((prepared, timeout_s))
}

fn prepare<'a>(
    context: &'a CommandContext,
    options: &LaunchOptions<'_>,
) -> Result<Prepared<'a>, CommandError> {
    let provider_id = options.provider;
    let provider = find_provider(&context.config, provider_id)?;
    reject_prohibited(&context.policy, provider_id, options.model)?;
    let model = find_model(&context.config, provider_id, options.model)?;
    reject_prohibited(&context.policy, provider_id, &model.id)?;
    let reference = format!("{provider_id}/{}", model.id);
    let history = context.read_history()?;
    if let Some(history) = &history
        && let Some(reason) = history.ban_reason(
            provider_id,
            &model.id,
            model.version.as_str().unwrap_or_default(),
        )?
    {
        return Err(CommandError::Rejected(format!(
            "{reference} está baneado por el usuario: {reason}"
        )));
    }
    if !provider.enabled || !model.enabled {
        return Err(CommandError::Rejected(format!(
            "{reference} está deshabilitado en proveedores.json"
        )));
    }
    let integration = resolve_integration(provider, options.orchestrator, Some(options.role))
        .map_err(CommandError::Rejected)?;
    let adapter = context.registry.find_or_generic(&integration.adaptador);
    let verified = adapter
        .descriptor()
        .integrations
        .iter()
        .any(|descriptor| descriptor.id == integration.adaptador && descriptor.verified);
    if !verified || provider.verification_state != "verificado" {
        return Err(CommandError::Rejected(format!(
            "adaptador {} sin verificar: no se lanza",
            integration.adaptador
        )));
    }
    let (effort, limitation) = resolve_effort(provider, model, Some(integration));
    if model.effort.is_some() && effort.is_none() {
        return Err(CommandError::Rejected(limitation.unwrap_or_default()));
    }
    check_paths(options)?;
    let role = WorkerRole::from_role(options.role)
        .ok_or_else(|| CommandError::Rejected(format!("rol no válido: {}", options.role)))?;
    if let Some(assignment) = options.assignment {
        let candidate = NightCandidate {
            provider: provider_id,
            model: &model.id,
            family: &model.family,
            version: &model.version,
        };
        reject_night_launch(context, history.as_ref(), assignment, &candidate)?;
    }
    let owned = |path: Option<&Path>| path.map(Path::to_path_buf);
    Ok(Prepared {
        provider,
        integration,
        adapter,
        request: LaunchRequest {
            model: model.id.clone(),
            alias: model
                .alias
                .as_ref()
                .and_then(Value::as_str)
                .map(str::to_owned),
            effort: effort.map(str::to_owned),
            role,
            orchestrator: options.orchestrator.map(str::to_owned),
            read_only: READ_ONLY_ROLES.contains(&options.role) || options.read_only,
            unsandboxed_authorized: options.unsandboxed_authorized,
            project: options.repo.to_path_buf(),
            scratch: owned(options.scratch),
            extra_dirs: options.extra_dirs.to_vec(),
            report: owned(options.report),
            brief_ref: owned(options.brief_ref),
            briefs: options.briefs.to_vec(),
            resources_dir: context.root.resources(),
        },
    })
}

fn reject_prohibited(policy: &Policy, provider: &str, model: &str) -> Result<(), CommandError> {
    match prohibition(policy, provider, model).filter(|reason| !reason.is_empty()) {
        Some(reason) => Err(CommandError::Rejected(format!(
            "{provider}/{model} está prohibido: {reason}"
        ))),
        None => Ok(()),
    }
}

fn check_paths(options: &LaunchOptions<'_>) -> Result<(), CommandError> {
    for (key, path) in [
        ("repo", Some(options.repo)),
        ("scratch", options.scratch),
        ("salida", options.report),
    ] {
        if path.is_some_and(|path| !path.as_os_str().is_empty() && !path.is_absolute()) {
            return Err(CommandError::Rejected(format!(
                "{key} debe ser una ruta absoluta"
            )));
        }
    }
    match options.extra_dirs.iter().find(|dir| !dir.is_absolute()) {
        Some(dir) => Err(CommandError::Rejected(format!(
            "add_dir debe ser una ruta absoluta: {}",
            dir.display()
        ))),
        None => Ok(()),
    }
}

fn stdin_label(spec: &ProcessSpec) -> &'static str {
    match spec.stdin {
        _ if spec.brief_by_file => "ignorado: brief por archivo",
        StdinKind::Brief => "brief",
        StdinKind::StreamJson => "stream-json",
        StdinKind::Empty => "ignorado: brief por archivo",
    }
}
