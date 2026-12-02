use std::collections::HashSet;
use std::path::Path;

use orq_core::config::{Provider, detect_new_versions};
use serde_json::{Map, Value, json};

use super::CommandError;
use super::capacity::{self, CapacityDocument};
use super::context::CommandContext;
use crate::providers::{Availability, ProbeRequest, ProviderIo};

pub struct CheckRequest<'a> {
    pub orchestrator: Option<&'a str>,
    pub capacity: Option<&'a Path>,
    pub catalog: bool,
}

pub fn check(
    context: &CommandContext,
    io: &ProviderIo,
    request: CheckRequest<'_>,
) -> Result<Map<String, Value>, CommandError> {
    let mut capacity = capacity::read(request.capacity)?;
    capacity::object(&mut capacity, "modelos")?;
    let probe = ProbeRequest {
        orchestrator: request.orchestrator.map(str::to_owned),
    };
    let mut result = Map::new();
    for provider in &context.config.providers {
        if !provider.enabled {
            result.insert(
                provider.id.clone(),
                json!({"habilitado": false, "estado_verificacion": provider.verification_state}),
            );
            continue;
        }
        let mut entry = Map::new();
        for integration in &provider.integrations {
            let availability = context
                .registry
                .find_or_generic(&integration.adaptador)
                .probe(integration, &probe, io)
                .unwrap_or_else(|error| Availability::failed(error.to_string()));
            entry.insert(
                integration.adaptador.clone(),
                serde_json::to_value(availability)?,
            );
        }
        if request.catalog {
            check_catalog(context, provider, io, &mut entry, &mut capacity)?;
        }
        result.insert(provider.id.clone(), entry.into());
    }
    if let Some(path) = request.capacity {
        capacity::write(path, &capacity)?;
    }
    Ok(result)
}

fn check_catalog(
    context: &CommandContext,
    provider: &Provider,
    io: &ProviderIo,
    entry: &mut Map<String, Value>,
    capacity: &mut CapacityDocument,
) -> Result<(), CommandError> {
    for integration in &provider.integrations {
        let adapter = context.registry.find_or_generic(&integration.adaptador);
        let models = match adapter.catalog(integration, io) {
            Err(error) => {
                entry.insert("catalogo".into(), format!("error: {error}").into());
                continue;
            }
            Ok(None) => continue,
            Ok(Some(models)) => models,
        };
        let offered: HashSet<&str> = models.iter().map(|model| model.id.as_str()).collect();
        let states = capacity::object(capacity, "modelos")?;
        for model in &provider.models {
            let state = if offered.contains(model.id.as_str()) {
                "verificado"
            } else {
                "no_disponible"
            };
            states.insert(format!("{}/{}", provider.id, model.id), state.into());
        }
        entry.insert("catalogo".into(), serde_json::to_value(&models)?);
        let notices = detect_new_versions(
            provider,
            models.iter().map(|model| model.id.as_str()),
            &context.policy,
        );
        if notices.is_empty() {
            continue;
        }
        let warnings = capacity::list(capacity, "avisos")?;
        for notice in &notices {
            let warning = Value::from(format!("{} {}", notice.warning, notice.suggestion));
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
        }
        entry.insert("versiones_nuevas".into(), serde_json::to_value(&notices)?);
    }
    Ok(())
}
