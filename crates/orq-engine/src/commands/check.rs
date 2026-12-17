use std::collections::HashSet;
use std::path::Path;

use orq_core::config::{ProhibitionMatcher, Provider, detect_new_versions};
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
    let prohibitions = ProhibitionMatcher::new(&context.policy);
    let mut catalog_warnings = Vec::new();
    for integration in &provider.integrations {
        let adapter = context.registry.find_or_generic(&integration.adaptador);
        let models = match adapter.catalog(integration, io) {
            Err(error) => {
                entry.insert("catalogo".into(), format!("error: {error}").into());
                catalog_warnings.clear();
                continue;
            }
            Ok(None) => continue,
            Ok(Some(models)) => models,
        };
        let offered: HashSet<&str> = models.iter().map(|model| model.id.as_str()).collect();
        catalog_warnings.clear();
        let states = capacity::object(capacity, "modelos")?;
        for model in &provider.models {
            let id = &model.id;
            let state = if offered.contains(model.id.as_str()) {
                "verificado"
            } else {
                if model.enabled {
                    catalog_warnings.push(json!({
                        "tipo": "configurado_ausente",
                        "modelo": id,
                        "mensaje": format!("{id} está habilitado en proveedores.json, pero el catálogo de esta sesión no lo ofrece: la selección lo excluye como no disponible"),
                    }));
                }
                "no_disponible"
            };
            states.insert(format!("{}/{id}", provider.id), state.into());
        }
        for model in &models {
            let id = &model.id;
            if !provider
                .models
                .iter()
                .any(|configured| &configured.id == id)
                && prohibitions.reason(&provider.id, id).is_none()
            {
                catalog_warnings.push(json!({
                    "tipo": "catalogo_sin_configurar",
                    "modelo": id,
                    "mensaje": format!("{id} figura en el catálogo, pero no está en proveedores.json"),
                }));
            }
        }
        entry.insert("catalogo".into(), serde_json::to_value(&models)?);
        let notices = detect_new_versions(
            provider,
            models.iter().map(|model| model.id.as_str()),
            &context.policy,
        );
        let prefix = format!("{}: el catálogo ofrece ", provider.id);
        if !notices.is_empty() || capacity.contains_key("avisos") {
            let warnings = capacity::list(capacity, "avisos")?;
            warnings.retain(|warning| {
                warning
                    .as_str()
                    .is_none_or(|text| !text.starts_with(&prefix))
            });
            for notice in &notices {
                let warning = Value::from(format!("{} {}", notice.warning, notice.suggestion));
                if !warnings.contains(&warning) {
                    warnings.push(warning);
                }
            }
        }
        if !notices.is_empty() {
            entry.insert("versiones_nuevas".into(), serde_json::to_value(&notices)?);
        }
    }
    if !catalog_warnings.is_empty() {
        let notices = entry.shift_remove("versiones_nuevas");
        entry.insert("avisos_catalogo".into(), json!(catalog_warnings));
        if let Some(notices) = notices {
            entry.insert("versiones_nuevas".into(), notices);
        }
    }
    Ok(())
}
