mod prohibition;
mod types;
mod validation;
mod versions;

use std::collections::BTreeMap;
use std::fmt;

use serde_json::{Value, json};

use crate::progress::canonical_role;
use crate::text::{non_empty_str, quoted_list, value_list, value_text};
pub use prohibition::{ProhibitionMatcher, prohibition};
pub use types::{
    Budget, ClaudeTier, Config, DEFAULT_LAUNCH_CONFIRMATION_FAMILIES, EscalationPolicy,
    ExplorationPolicy, Integration, Model, Object, Policy, Prohibition, Provider, SelectionPolicy,
};
pub(crate) use validation::READ_ONLY_MODES;
pub use validation::{
    CRITICALITIES, MODEL, ROLES, TIERS, ValidationRegistry, validate_policy,
    validate_provider_toggle, validate_providers,
};
pub use versions::{VersionNotice, detect_new_versions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub errors: Vec<String>,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Configuración no válida:")?;
        for error in &self.errors {
            write!(formatter, "\n  - {error}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigError {}

pub fn parse_document(text: &str, name: &str) -> Result<Value, ConfigError> {
    serde_json::from_str(text).map_err(|error| ConfigError {
        errors: vec![format!(
            "{name}: JSON no válido en línea {}, columna {}",
            error.line(),
            error.column()
        )],
    })
}

pub fn load(
    providers: &str,
    policy: &str,
    registry: &ValidationRegistry<'_>,
) -> Result<(Config, Policy), ConfigError> {
    let providers = parse_document(providers, "proveedores.json")?;
    let policy = parse_document(policy, "politica.json")?;
    load_values(providers, policy, registry)
}

pub fn load_values(
    providers: Value,
    policy: Value,
    registry: &ValidationRegistry<'_>,
) -> Result<(Config, Policy), ConfigError> {
    checked(validate_configuration(&providers, &policy, registry))?;
    Ok((
        serde_json::from_value(providers).map_err(|_| incompatible("proveedores.json"))?,
        serde_json::from_value(policy).map_err(|_| incompatible("politica.json"))?,
    ))
}

pub fn load_providers(
    providers: &str,
    registry: &ValidationRegistry<'_>,
) -> Result<Config, ConfigError> {
    let providers = parse_document(providers, "proveedores.json")?;
    checked(validate_providers(&providers, registry))?;
    serde_json::from_value(providers).map_err(|_| incompatible("proveedores.json"))
}

pub fn load_policy(policy: &str) -> Result<Policy, ConfigError> {
    let policy = parse_document(policy, "politica.json")?;
    checked(validate_policy(&policy))?;
    serde_json::from_value(policy).map_err(|_| incompatible("politica.json"))
}

fn checked(errors: Vec<String>) -> Result<(), ConfigError> {
    if errors.is_empty() {
        Ok(())
    } else {
        Err(ConfigError { errors })
    }
}

fn incompatible(name: &str) -> ConfigError {
    ConfigError {
        errors: vec![format!(
            "{name}: estructura incompatible con la configuración v1"
        )],
    }
}

pub fn validate_configuration(
    providers: &Value,
    policy: &Value,
    registry: &ValidationRegistry<'_>,
) -> Vec<String> {
    let mut errors = validate_providers(providers, registry);
    errors.extend(validate_policy(policy));
    if !errors.is_empty() {
        return errors;
    }

    let rules = policy["modelos_prohibidos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|rule| Some((rule["patron"].as_str()?, rule["motivo"].as_str()?)));
    let prohibitions = ProhibitionMatcher::from_rules(rules);
    for provider in providers["proveedores"].as_array().into_iter().flatten() {
        let provider_id = value_text(&provider["id"]);
        for model in provider["modelos"].as_array().into_iter().flatten() {
            if model["habilitado"] != true {
                continue;
            }
            let model_id = value_text(&model["id"]);
            if let Some(reason) = prohibitions.reason(&provider_id, &model_id) {
                errors.push(format!(
                    "proveedores[{provider_id}].modelos[{model_id}]: habilitado pero prohibido ({reason})"
                ));
            }
        }
    }
    errors
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct LookupError(pub String);

pub fn find_provider<'a>(config: &'a Config, id: &str) -> Result<&'a Provider, LookupError> {
    config
        .providers
        .iter()
        .find(|provider| provider.id == id)
        .ok_or_else(|| LookupError(format!("proveedor desconocido: {id}")))
}

pub fn find_model<'a>(
    config: &'a Config,
    provider: &str,
    id_or_alias: &str,
) -> Result<&'a Model, LookupError> {
    find_provider(config, provider)?
        .models
        .iter()
        .find(|model| {
            model.id == id_or_alias
                || model.alias.as_ref().and_then(Value::as_str) == Some(id_or_alias)
        })
        .ok_or_else(|| LookupError(format!("modelo desconocido en {provider}: {id_or_alias}")))
}

pub fn same_model(config: &Config, left: &str, right: &str) -> bool {
    let (Some((left_provider, left_id)), Some((right_provider, right_id))) =
        (left.split_once('/'), right.split_once('/'))
    else {
        return false;
    };
    if left_id == right_id {
        return true;
    }

    let family_version = |provider, id| {
        let model = find_provider(config, provider)
            .ok()?
            .models
            .iter()
            .find(|model| model.id == id)?;
        Some((
            non_empty_str(&model.family)?,
            non_empty_str(&model.version)?,
        ))
    };
    family_version(left_provider, left_id)
        .is_some_and(|identity| family_version(right_provider, right_id) == Some(identity))
}

pub fn validate_task_taxonomy<'a>(
    taxonomy: &BTreeMap<String, Vec<Value>>,
    categories: &'a Value,
    subcategory: &Value,
) -> Result<&'a Value, String> {
    let values = categories
        .as_array()
        .filter(|values| !values.is_empty())
        .ok_or("tarea.categorias: lista no vacía")?;
    let subcategories = |category: &Value| category.as_str().and_then(|name| taxonomy.get(name));
    let unknown: Vec<_> = values
        .iter()
        .filter(|category| subcategories(category).is_none())
        .cloned()
        .collect();
    if !unknown.is_empty() {
        let mut message = format!(
            "tarea.categorias: {} no están en la taxonomía ({})",
            value_list(&unknown),
            quoted_list(taxonomy.keys().map(String::as_str))
        );
        for category in &unknown {
            if let Some(suggestion) = category_suggestion(taxonomy, category) {
                message.push_str("; ");
                message.push_str(&suggestion);
            }
        }
        return Err(message);
    }
    if !subcategory.is_null()
        && subcategory != ""
        && !values
            .iter()
            .any(|category| subcategories(category).is_some_and(|subs| subs.contains(subcategory)))
    {
        return Err(format!(
            "tarea.subcategoria: '{}' no pertenece a {}",
            value_text(subcategory),
            value_list(values)
        ));
    }
    Ok(categories)
}

fn category_suggestion(
    taxonomy: &BTreeMap<String, Vec<Value>>,
    category: &Value,
) -> Option<String> {
    let name = category.as_str()?;
    if let Some((parent, _)) = taxonomy
        .iter()
        .find(|(_, children)| children.contains(category))
    {
        return Some(format!(
            "usa categorias: {} y subcategoria: {category}",
            json!([parent])
        ));
    }

    let role_category = match canonical_role(name) {
        "exploracion" => "investigacion",
        "integracion" => "integracion-apis",
        role => role,
    };
    let candidate = taxonomy
        .get_key_value(role_category)
        .map(|(key, _)| key)
        .or_else(|| {
            let name = name.to_lowercase();
            taxonomy
                .keys()
                .filter_map(|candidate| {
                    similar_category(&name, &candidate.to_lowercase())
                        .map(|difference| (difference, candidate))
                })
                .min()
                .map(|(_, candidate)| candidate)
        })?;
    Some(format!("usa categorias: {}", json!([candidate])))
}

fn similar_category(input: &str, category: &str) -> Option<usize> {
    let input_len = input.chars().count();
    let category_len = category.chars().count();
    let common_start = input
        .chars()
        .zip(category.chars())
        .take_while(|(left, right)| left == right)
        .count();
    let common_end = input
        .chars()
        .rev()
        .zip(category.chars().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let common = (common_start + common_end).min(input_len.min(category_len));
    let difference = input_len.max(category_len) - common;
    (common >= 4 && difference <= 2).then_some(difference)
}

pub fn resolve_effort<'a>(
    provider: &'a Provider,
    model: &'a Model,
    integration: Option<&Integration>,
) -> (Option<&'a str>, Option<String>) {
    let Some(requested) = model.effort.as_deref() else {
        return (
            None,
            Some("el modelo no permite configurar esfuerzo".into()),
        );
    };
    let target = if requested == "maximo" {
        let Some(target) = model.efforts.as_ref().and_then(|efforts| {
            provider
                .effort_order
                .iter()
                .rev()
                .find(|effort| efforts.contains(effort))
        }) else {
            return (
                None,
                Some("'maximo' exige una lista de esfuerzos verificada".into()),
            );
        };
        target.as_str()
    } else {
        requested
    };
    if integration.is_some_and(|integration| integration.esfuerzo_por_invocacion == Some(false)) {
        let default = model.default_effort.as_ref().unwrap_or(&Value::Null);
        if default.as_str() != Some(target) {
            return (
                None,
                Some(format!(
                    "la integración no fija esfuerzo por invocación y el predeterminado ({}) no es {target}",
                    value_text(default)
                )),
            );
        }
        return (
            Some(target),
            Some("esfuerzo garantizado solo por el valor predeterminado del modelo".into()),
        );
    }
    (Some(target), None)
}
