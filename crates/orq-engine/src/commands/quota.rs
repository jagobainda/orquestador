use std::path::Path;

use chrono::Utc;
use orq_core::config::{Provider, find_provider};
use orq_core::provider::IntegrationKind;
use orq_core::text::{has_content, value_text};
use orq_core::time::utc_seconds;
use serde_json::{Map, Value, json};

use super::CommandError;
use super::capacity::{self, CapacityDocument};
use super::context::CommandContext;
use crate::providers::{ProviderIo, QuotaSnapshot};

const WINDOW_KEYS: [&str; 4] = ["id", "duracion_min", "restante_pct", "reset"];

pub struct QuotaRequest<'a> {
    pub provider: Option<&'a str>,
    pub budget: Option<&'a str>,
    pub remaining: Option<f64>,
    pub source: Option<&'a str>,
    pub time: Option<&'a str>,
    pub capacity: Option<&'a Path>,
}

struct Reading {
    observation: Value,
    observations: Vec<(String, Value)>,
    warnings: Option<(String, Vec<String>)>,
    missing_meter_warnings: Vec<Value>,
}

pub fn quota(
    context: &CommandContext,
    io: &ProviderIo,
    request: QuotaRequest<'_>,
) -> Result<Value, CommandError> {
    let mut capacity = capacity::read(request.capacity)?;
    let reading = match request.budget.filter(|budget| !budget.is_empty()) {
        Some(budget) => manual(context, &request, budget)?,
        None => automatic(context, io, request.provider)?,
    };
    let budgets = capacity::object(&mut capacity, "presupuestos")?;
    budgets.extend(reading.observations.iter().cloned());
    if let Some((provider, warnings)) = &reading.warnings {
        let prefix = format!("{provider}: medidor ");
        let known = capacity::list(&mut capacity, "avisos")?;
        let mut merged: Vec<Value> = Vec::new();
        for warning in known
            .drain(..)
            .filter(|warning| {
                warning
                    .as_str()
                    .is_none_or(|text| !text.starts_with(&prefix))
            })
            .chain(warnings.iter().map(|text| text.as_str().into()))
        {
            if !merged.contains(&warning) {
                merged.push(warning);
            }
        }
        *known = merged;
    }
    if let Some(path) = request.capacity {
        capacity::write(path, &capacity)?;
    }
    if context.uses_default_config() {
        update_cache(context, &reading.observations)?;
    }
    if !reading.missing_meter_warnings.is_empty() {
        let warnings = capacity::list(&mut capacity, "avisos")?;
        for warning in reading.missing_meter_warnings {
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
    }
    Ok(json!({
        "lectura": reading.observation,
        "presupuestos": capacity["presupuestos"],
        "avisos": capacity.get("avisos").cloned().unwrap_or_else(|| json!([])),
    }))
}

fn manual(
    context: &CommandContext,
    request: &QuotaRequest<'_>,
    budget: &str,
) -> Result<Reading, CommandError> {
    if !context.config.budgets.contains_key(budget) {
        return Err(CommandError::Exit(format!(
            "presupuesto desconocido: {budget}"
        )));
    }
    let remaining = request.remaining.ok_or_else(|| {
        CommandError::Exit("--restante es obligatorio en una lectura manual".into())
    })?;
    let source = request
        .source
        .filter(|source| !source.is_empty())
        .unwrap_or("usuario");
    let time = request
        .time
        .filter(|time| !time.is_empty())
        .map_or_else(now, str::to_owned);
    let observation = json!({
        "restante_pct": remaining,
        "bloqueado": remaining <= 0.0,
        "fuente": format!("manual: {source}"),
        "hora": time,
        "ventanas": [],
    });
    Ok(Reading {
        observations: vec![(budget.to_owned(), observation.clone())],
        observation,
        warnings: None,
        missing_meter_warnings: Vec::new(),
    })
}

fn automatic(
    context: &CommandContext,
    io: &ProviderIo,
    provider_id: Option<&str>,
) -> Result<Reading, CommandError> {
    let provider_id = provider_id
        .ok_or_else(|| CommandError::Rejected("indica --proveedor o --presupuesto".into()))?;
    let provider = find_provider(&context.config, provider_id).map_err(|error| {
        match context.config.budgets.get(provider_id) {
            Some(budget) => {
                let owner = &budget.provider;
                CommandError::Rejected(format!(
                    "{error}; es un presupuesto de {owner}: usa --presupuesto {provider_id} o --proveedor {owner}"
                ))
            }
            None => error.into(),
        }
    })?;
    if !provider.enabled {
        return Err(CommandError::Rejected(format!(
            "{} está deshabilitado en proveedores.json: no se consulta su cuota",
            provider.id
        )));
    }
    let snapshot = read_snapshot(context, io, provider)?.ok_or_else(|| {
        CommandError::Exit(format!(
            "{}: sin consulta automática verificada; usa --presupuesto/--restante con la lectura del panel",
            provider.id
        ))
    })?;
    assign(context, snapshot)
}

fn read_snapshot(
    context: &CommandContext,
    io: &ProviderIo,
    provider: &Provider,
) -> Result<Option<QuotaSnapshot>, CommandError> {
    let Some(integration) = provider.integrations.iter().find(|integration| {
        context
            .registry
            .find(&integration.adaptador)
            .and_then(|adapter| {
                adapter
                    .descriptor()
                    .integrations
                    .iter()
                    .find(|descriptor| descriptor.id == integration.adaptador)
            })
            .is_some_and(|descriptor| {
                descriptor.quota_source.is_some() || descriptor.kind == IntegrationKind::Simulado
            })
    }) else {
        return Ok(None);
    };
    let adapter = context.registry.find_or_generic(&integration.adaptador);
    Ok(adapter.quota(integration, io)?.map(|mut snapshot| {
        if snapshot.provider == adapter.descriptor().id {
            snapshot.provider = provider.id.clone();
        }
        snapshot
    }))
}

fn assign(context: &CommandContext, mut snapshot: QuotaSnapshot) -> Result<Reading, CommandError> {
    if snapshot.source == capacity::ANTIGRAVITY_QUOTA_SOURCE {
        snapshot
            .meters
            .iter_mut()
            .for_each(capacity::flag_unstarted_window);
    }
    let budgets = context
        .budgets_in_document_order()
        .map_err(|error| CommandError::Invalid(error.to_string()))?;
    let mut used = vec![false; snapshot.meters.len()];
    let mut observations = Vec::new();
    let mut missing_meter_warnings = Vec::new();
    for (id, budget) in budgets {
        if budget.provider != snapshot.provider || budget.quota_source != snapshot.source {
            continue;
        }
        let key = ["limit_id", "scope"]
            .into_iter()
            .find(|key| budget.meter.contains_key(*key));
        let matched: Vec<usize> = key
            .map(|key| {
                (0..snapshot.meters.len())
                    .filter(|&index| field(&snapshot.meters[index], key) == &budget.meter[key])
                    .collect()
            })
            .unwrap_or_default();
        if let Some(key) = key.filter(|_| matched.is_empty()) {
            let provider = &snapshot.provider;
            let matcher = value_text(&budget.meter[key]);
            missing_meter_warnings.push(
                format!(
                    "{provider}: el presupuesto {id} no coincide con ningún medidor de esta lectura ({key} {matcher}): restante desconocido; el grupo puede no existir en el plan de la cuenta o el modelo puede haber cambiado de id"
                )
                .into(),
            );
        }
        let mut remaining: Option<&Value> = None;
        for &index in &matched {
            used[index] = true;
            let candidate = field(&snapshot.meters[index], "restante_pct");
            if remaining.is_none_or(|current| number(candidate) < number(current)) {
                remaining = Some(candidate);
            }
        }
        let windows: Vec<Value> = matched
            .iter()
            .map(|&index| {
                let meter = &snapshot.meters[index];
                let mut window = WINDOW_KEYS
                    .iter()
                    .map(|key| ((*key).to_owned(), field(meter, key).clone()))
                    .collect::<Map<_, _>>();
                if let Some(flag) = meter.get(capacity::UNSTARTED_WINDOW) {
                    window.insert(capacity::UNSTARTED_WINDOW.into(), flag.clone());
                }
                window.into()
            })
            .collect();
        observations.push((
            id.to_owned(),
            json!({
                "restante_pct": remaining.cloned().unwrap_or(Value::Null),
                "bloqueado": matched
                    .iter()
                    .any(|&index| field(&snapshot.meters[index], "bloqueado") == &Value::Bool(true)),
                "fuente": snapshot.source,
                "hora": snapshot.observed_at,
                "ventanas": windows,
            }),
        ));
    }
    let mut warnings: Vec<String> = snapshot
        .meters
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|(meter, _)| {
            let scope = Some(field(meter, "scope"))
                .filter(|scope| has_content(scope))
                .unwrap_or_else(|| field(meter, "limit_id"));
            let remaining = match field(meter, "restante_pct") {
                Value::Null => "restante desconocido".into(),
                remaining => format!("{} % restante", value_text(remaining)),
            };
            format!(
                "{}: medidor {} (scope/limit {}) sin presupuesto en proveedores.json: {remaining}",
                snapshot.provider,
                value_text(field(meter, "id")),
                value_text(scope),
            )
        })
        .collect();
    warnings.extend(snapshot.warnings.iter().cloned());
    Ok(Reading {
        observation: serde_json::to_value(&snapshot)?,
        observations,
        warnings: Some((snapshot.provider.clone(), warnings)),
        missing_meter_warnings,
    })
}

fn update_cache(
    context: &CommandContext,
    observations: &[(String, Value)],
) -> Result<(), CommandError> {
    let path = context.root.capacity();
    let _lock = context.root.lock_capacity()?;
    let mut budgets = match capacity::read(Some(&path))
        .ok()
        .and_then(|mut cache| cache.remove("presupuestos"))
    {
        Some(Value::Object(budgets)) => budgets,
        _ => Map::new(),
    };
    budgets.extend(observations.iter().cloned());
    let cache = CapacityDocument::from_iter([("presupuestos".into(), budgets.into())]);
    capacity::write(&path, &cache)
}

fn field<'a>(meter: &'a Map<String, Value>, key: &str) -> &'a Value {
    meter.get(key).unwrap_or(&Value::Null)
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::INFINITY)
}

fn now() -> String {
    utc_seconds(Utc::now())
}
