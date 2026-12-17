use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::provider::{IntegrationDescriptor, ProviderDescriptor};

use super::types::{ClaudeTier, Object};
use crate::text::{json_type_name, quoted_list, value_list, value_text};

pub const TIERS: &[&str] = &["ligero", "estandar", "premium"];
pub const CRITICALITIES: &[&str] = &["baja", "media", "alta", "critica"];
pub const ROLES: &[&str] = &["exploracion", "implementacion", "integracion", "revision"];

pub(crate) const READ_ONLY_MODES: &[&str] = &["forzada", "parcial", "no_verificada", "no"];
const VERIFICATION_STATES: &[&str] = &["verificado", "parcial", "pendiente"];
const BUDGET_PROFILES: &[&str] = &["normal", "breve"];
const INTEGRATION_KINDS: &[&str] = &["nativo", "cli", "simulado"];

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{1,31}\z").unwrap());
pub static MODEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}\z").unwrap());
static EFFORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,16}\z").unwrap());
static CREDENTIAL_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(api[_-]?key|token|secret|password|credencial|contrasena)").unwrap()
});

#[derive(Debug, Clone)]
pub struct ValidationRegistry<'a> {
    adapters: Vec<&'a IntegrationDescriptor>,
    quota_sources: Vec<&'a str>,
    meter_diagnostic: &'a str,
}

impl<'a> ValidationRegistry<'a> {
    pub fn new(
        descriptors: impl IntoIterator<Item = &'a ProviderDescriptor>,
        quota_sources: impl IntoIterator<Item = &'a str>,
        meter_diagnostic: &'a str,
    ) -> Self {
        let mut adapters: Vec<_> = descriptors
            .into_iter()
            .flat_map(|descriptor| descriptor.integrations)
            .collect();
        adapters.sort_unstable_by_key(|adapter| adapter.id);

        let mut sources = Vec::new();
        for source in quota_sources.into_iter().chain(["manual"]) {
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
        Self {
            adapters,
            quota_sources: sources,
            meter_diagnostic,
        }
    }
}

pub fn validate_provider_toggle(id: &str, state: &str, enabled: bool) -> Result<(), String> {
    if enabled && state != "verificado" {
        return Err(format!(
            "proveedores[{id}]: no se puede habilitar un proveedor con estado_verificacion '{state}'"
        ));
    }
    Ok(())
}

pub fn validate_providers(config: &Value, registry: &ValidationRegistry<'_>) -> Vec<String> {
    let Some(config) = config.as_object() else {
        return vec!["raíz: debe ser un objeto".into()];
    };
    let mut errors = Vec::new();
    keys(
        config,
        "proveedores.json",
        &["presupuestos", "proveedores", "version_esquema"],
        &[],
        &mut errors,
    );
    if field(config, "version_esquema").as_i64() != Some(1) {
        errors.push("version_esquema: se esperaba 1".into());
    }
    let empty = Object::new();
    let budgets = field(config, "presupuestos");
    let budgets = if budgets.is_null() {
        Some(&empty)
    } else {
        budgets.as_object()
    };
    let providers = field(config, "proveedores");
    let providers = if providers.is_null() {
        Some([].as_slice())
    } else {
        providers.as_array().map(Vec::as_slice)
    };
    let (Some(budgets), Some(providers)) = (budgets, providers) else {
        errors.push("presupuestos debe ser objeto y proveedores lista".into());
        return errors;
    };
    let provider_ids = ids(providers);
    for (id, budget) in budgets {
        budget_errors(id, budget, &provider_ids, registry, &mut errors);
    }
    if duplicates(&provider_ids) {
        errors.push("proveedores: ids duplicados".into());
    }
    for (index, provider) in providers.iter().enumerate() {
        let Some(provider) = provider.as_object() else {
            errors.push(format!("proveedores[{index}]: debe ser un objeto"));
            continue;
        };
        let index = json!(index);
        let id = value_text(provider.get("id").unwrap_or(&index));
        provider_errors(
            provider,
            &format!("proveedores[{id}]"),
            &provider_ids,
            budgets,
            registry,
            &mut errors,
        );
    }
    errors
}

fn budget_errors(
    id: &str,
    budget: &Value,
    provider_ids: &[&Value],
    registry: &ValidationRegistry<'_>,
    errors: &mut Vec<String>,
) {
    let path = format!("presupuestos.{id}");
    if !ID.is_match(id) {
        errors.push(format!(
            "{path}: id no válido (minúsculas, dígitos y guiones)"
        ));
    }
    let Some(budget) = budget.as_object() else {
        errors.push(format!("{path}: debe ser un objeto"));
        return;
    };
    keys(
        budget,
        &path,
        &[
            "fuente_cuota",
            "medidor",
            "proveedor",
            "reserva_cierre_pct",
            "umbral_presion_pct",
        ],
        &["nombre", "perfil", "max_en_vuelo"],
        errors,
    );
    let owner = field(budget, "proveedor");
    if !includes(provider_ids.iter().copied(), owner) {
        errors.push(format!(
            "{path}.proveedor: '{}' no es un proveedor definido",
            value_text(owner)
        ));
    }
    require_choice(
        field(budget, "fuente_cuota"),
        &registry.quota_sources,
        &format!("{path}.fuente_cuota"),
        errors,
    );
    if !field(budget, "medidor").as_object().is_some_and(|meter| {
        meter
            .keys()
            .all(|key| matches!(key.as_str(), "scope" | "limit_id"))
    }) {
        errors.push(format!("{path}.medidor: {}", registry.meter_diagnostic));
    }
    let reserve = field(budget, "reserva_cierre_pct");
    let pressure = field(budget, "umbral_presion_pct");
    percentage(reserve, &format!("{path}.reserva_cierre_pct"), errors);
    percentage(pressure, &format!("{path}.umbral_presion_pct"), errors);
    if pressure
        .as_f64()
        .zip(reserve.as_f64())
        .is_some_and(|(pressure, reserve)| pressure <= reserve)
    {
        errors.push(format!(
            "{path}: umbral_presion_pct debe ser mayor que reserva_cierre_pct"
        ));
    }
    if let Some(profile) = budget.get("perfil") {
        require_choice(profile, BUDGET_PROFILES, &format!("{path}.perfil"), errors);
    }
    if let Some(limit) = budget.get("max_en_vuelo") {
        integer_range(limit, 1, 8, &format!("{path}.max_en_vuelo"), errors);
    }
}

fn provider_errors(
    provider: &Object,
    path: &str,
    provider_ids: &[&Value],
    budgets: &Object,
    registry: &ValidationRegistry<'_>,
    errors: &mut Vec<String>,
) {
    keys(
        provider,
        path,
        &[
            "concurrencia_max",
            "estado_verificacion",
            "habilitado",
            "id",
            "integraciones",
            "modelo_predeterminado",
            "modelos",
            "nombre",
            "orden_esfuerzos",
            "timeouts_s",
        ],
        &["verificacion"],
        errors,
    );
    let id = field(provider, "id");
    if !provider
        .get("id")
        .is_some_and(|id| ID.is_match(&value_text(id)))
    {
        errors.push(format!(
            "{path}.id: no válido (minúsculas, dígitos y guiones)"
        ));
    }
    let enabled = field(provider, "habilitado");
    boolean(enabled, &format!("{path}.habilitado"), errors);
    if let Some(state) = require_choice(
        field(provider, "estado_verificacion"),
        VERIFICATION_STATES,
        &format!("{path}.estado_verificacion"),
        errors,
    ) && let Err(error) =
        validate_provider_toggle(&value_text(id), state, enabled.as_bool() == Some(true))
    {
        errors.push(error);
    }

    integer_range(
        field(provider, "concurrencia_max"),
        1,
        8,
        &format!("{path}.concurrencia_max"),
        errors,
    );
    if let Some(timeouts) = exact_keys(field(provider, "timeouts_s"), ROLES) {
        for (role, seconds) in timeouts {
            integer_range(
                seconds,
                60,
                86400,
                &format!("{path}.timeouts_s.{role}"),
                errors,
            );
        }
    } else {
        errors.push(format!(
            "{path}.timeouts_s: debe definir exactamente {}",
            quoted_list(ROLES.iter().copied())
        ));
    }

    let effort_order = nonempty_array(field(provider, "orden_esfuerzos")).filter(|efforts| {
        efforts.iter().all(|effort| {
            effort
                .as_str()
                .is_some_and(|effort| EFFORT.is_match(effort))
        }) && !duplicates(&efforts.iter().collect::<Vec<_>>())
    });
    let effort_order = effort_order.unwrap_or_else(|| {
        errors.push(format!(
            "{path}.orden_esfuerzos: lista no vacía de esfuerzos únicos en orden ascendente"
        ));
        &[]
    });

    if let Some(integrations) = nonempty_array(field(provider, "integraciones")) {
        for (index, integration) in integrations.iter().enumerate() {
            integration_errors(
                integration,
                &format!("{path}.integraciones[{index}]"),
                provider_ids,
                registry,
                errors,
            );
        }
    } else {
        errors.push(format!("{path}.integraciones: lista no vacía"));
    }

    let Some(models) = nonempty_array(field(provider, "modelos")) else {
        errors.push(format!("{path}.modelos: lista no vacía"));
        return;
    };
    let model_ids = ids(models);
    if duplicates(&model_ids) {
        errors.push(format!("{path}.modelos: ids duplicados"));
    }
    if !includes(model_ids, field(provider, "modelo_predeterminado")) {
        errors.push(format!("{path}.modelo_predeterminado: no está en modelos"));
    }
    for model in models {
        if let Some(model) = model.as_object() {
            let model_id = value_text(field(model, "id"));
            model_errors(
                model,
                &format!("{path}.modelos[{model_id}]"),
                id,
                effort_order,
                budgets,
                errors,
            );
        } else {
            errors.push(format!("{path}.modelos: cada modelo debe ser un objeto"));
        }
    }
}

fn integration_errors(
    integration: &Value,
    path: &str,
    provider_ids: &[&Value],
    registry: &ValidationRegistry<'_>,
    errors: &mut Vec<String>,
) {
    let Some(integration) = integration.as_object() else {
        errors.push(format!("{path}: debe ser un objeto"));
        return;
    };
    keys(
        integration,
        path,
        &["adaptador", "escritura", "solo_lectura", "tipo"],
        &[
            "ejecutable",
            "solo_desde",
            "esfuerzo_por_invocacion",
            "escritura_comandos",
            "red",
        ],
        errors,
    );
    let adapter = field(integration, "adaptador");
    let Some(descriptor) = registry
        .adapters
        .iter()
        .find(|desc| adapter.as_str() == Some(desc.id))
    else {
        errors.push(format!(
            "{path}.adaptador: '{}' no registrado; disponibles: {}",
            value_text(adapter),
            quoted_list(registry.adapters.iter().map(|desc| desc.id))
        ));
        return;
    };
    let kind = field(integration, "tipo");
    require_choice(kind, INTEGRATION_KINDS, &format!("{path}.tipo"), errors);
    if kind == "nativo" {
        if integration.contains_key("ejecutable") {
            errors.push(format!(
                "{path}.ejecutable: una integración nativa no lanza ejecutables"
            ));
        }
    } else {
        let executable = field(integration, "ejecutable");
        if !is_choice(executable, descriptor.executables) {
            errors.push(format!(
                "{path}.ejecutable: '{}' no permitido para {}; admitidos: {}",
                value_text(executable),
                descriptor.id,
                quoted_list(descriptor.executables.iter().copied())
            ));
        }
    }
    if integration
        .get("solo_desde")
        .is_some_and(|origin| !includes(provider_ids.iter().copied(), origin))
    {
        errors.push(format!("{path}.solo_desde: proveedor desconocido"));
    }
    boolean(
        field(integration, "escritura"),
        &format!("{path}.escritura"),
        errors,
    );
    require_choice(
        field(integration, "solo_lectura"),
        READ_ONLY_MODES,
        &format!("{path}.solo_lectura"),
        errors,
    );
    for name in ["esfuerzo_por_invocacion", "escritura_comandos", "red"] {
        if let Some(value) = integration.get(name) {
            boolean(value, &format!("{path}.{name}"), errors);
        }
    }
}

fn model_errors(
    model: &Object,
    path: &str,
    provider_id: &Value,
    effort_order: &[Value],
    budgets: &Object,
    errors: &mut Vec<String>,
) {
    keys(
        model,
        path,
        &[
            "esfuerzo",
            "esfuerzos",
            "familia",
            "gama",
            "habilitado",
            "id",
            "presupuestos",
            "version",
        ],
        &[
            "alias",
            "esfuerzo_predeterminado",
            "roles",
            "hipotesis",
            "equivalente_claude",
        ],
        errors,
    );
    if !model
        .get("id")
        .is_some_and(|id| MODEL.is_match(&value_text(id)))
    {
        errors.push(format!("{path}.id: no válido"));
    }
    if model
        .get("alias")
        .is_some_and(|alias| !MODEL.is_match(&value_text(alias)))
    {
        errors.push(format!("{path}.alias: no válido"));
    }
    let enabled = field(model, "habilitado");
    boolean(enabled, &format!("{path}.habilitado"), errors);
    if let Some(tier) = model.get("equivalente_claude") {
        require_choice(
            tier,
            ClaudeTier::NAMES,
            &format!("{path}.equivalente_claude"),
            errors,
        );
    }
    let tier = field(model, "gama");
    if !tier.is_null() && !is_choice(tier, TIERS) {
        errors.push(format!(
            "{path}.gama: debe ser uno de {} o null",
            quoted_list(TIERS.iter().copied())
        ));
    }
    if enabled.as_bool() == Some(true) && tier.is_null() {
        errors.push(format!("{path}: un modelo habilitado necesita gama"));
    }
    let efforts = field(model, "esfuerzos");
    let efforts = match efforts {
        Value::Array(values)
            if values
                .iter()
                .all(|value| value.as_str().is_some_and(|effort| EFFORT.is_match(effort))) =>
        {
            let missing: Vec<_> = values
                .iter()
                .filter(|effort| !includes(effort_order, effort))
                .cloned()
                .collect();
            if missing.is_empty() {
                efforts
            } else {
                errors.push(format!(
                    "{path}.esfuerzos: faltan en orden_esfuerzos los esfuerzos {}. Quita esos valores de esfuerzos o añádelos a orden_esfuerzos",
                    value_list(&missing)
                ));
                &Value::Null
            }
        }
        Value::Null => efforts,
        _ => {
            errors.push(format!(
                "{path}.esfuerzos: lista null o subconjunto de orden_esfuerzos {}",
                value_list(effort_order)
            ));
            &Value::Null
        }
    };
    let effort = field(model, "esfuerzo");
    let allows_effort = |effort| {
        efforts
            .as_array()
            .is_some_and(|efforts| includes(efforts, effort))
    };
    if effort == "maximo" {
        if nonempty_array(efforts).is_none() {
            errors.push(format!(
                "{path}.esfuerzo: 'maximo' exige una lista de esfuerzos verificada"
            ));
        }
    } else if !effort.is_null() && !allows_effort(effort) {
        let admitted = efforts.as_array().map_or_else(
            || "los esfuerzos verificados".into(),
            |efforts| value_list(efforts),
        );
        errors.push(format!(
            "{path}.esfuerzo: '{}' no está en esfuerzos admitidos; usa uno de {admitted} o 'maximo'",
            value_text(effort)
        ));
    }
    let default = field(model, "esfuerzo_predeterminado");
    if !default.is_null() && !allows_effort(default) {
        errors.push(format!(
            "{path}.esfuerzo_predeterminado: no está en esfuerzos"
        ));
    }

    if let Some(model_budgets) = nonempty_array(field(model, "presupuestos")) {
        for budget in model_budgets {
            let display = value_text(budget);
            match budget.as_str().and_then(|id| budgets.get(id)) {
                None => errors.push(format!("{path}.presupuestos: '{display}' no definido")),
                Some(budget)
                    if budget
                        .as_object()
                        .is_some_and(|budget| field(budget, "proveedor") != provider_id) =>
                {
                    errors.push(format!(
                        "{path}.presupuestos: '{display}' pertenece a otro proveedor"
                    ))
                }
                Some(_) => (),
            }
        }
    } else {
        errors.push(format!(
            "{path}.presupuestos: lista no vacía de ids de presupuesto"
        ));
    }
    if model
        .get("roles")
        .is_some_and(|roles| !subset(roles, ROLES))
    {
        errors.push(format!(
            "{path}.roles: subconjunto de {}",
            quoted_list(ROLES.iter().copied())
        ));
    }
    if model.get("hipotesis").is_some_and(|hypotheses| {
        !hypotheses.as_object().is_some_and(|hypotheses| {
            hypotheses
                .values()
                .all(|value| is_choice(value, &["favorable", "desfavorable"]))
        })
    }) {
        errors.push(format!(
            "{path}.hipotesis: objeto categoria -> 'favorable'|'desfavorable'"
        ));
    }
}

pub fn validate_policy(policy: &Value) -> Vec<String> {
    let Some(policy) = policy.as_object() else {
        return vec!["politica.json: debe ser un objeto".into()];
    };
    let mut errors = Vec::new();
    keys(
        policy,
        "politica.json",
        &[
            "cuota_caducidad_min",
            "escalado",
            "exploracion",
            "reserva_orquestador_pct",
            "seleccion",
            "taxonomia",
            "version_esquema",
        ],
        &[
            "familias_confirmacion_lanzamiento",
            "modelos_prohibidos",
            "reserva_libre_antes_reset_min",
        ],
        &mut errors,
    );
    if field(policy, "version_esquema").as_i64() != Some(1) {
        errors.push("politica.version_esquema: se esperaba 1".into());
    }
    if policy.get("modelos_prohibidos").is_some_and(|rules| {
        !rules.as_array().is_some_and(|rules| {
            rules.iter().all(|rule| {
                exact_keys(rule, &["patron", "motivo"]).is_some_and(|rule| {
                    field(rule, "patron")
                        .as_str()
                        .is_some_and(|pattern| !pattern.is_empty())
                        && field(rule, "motivo").is_string()
                })
            })
        })
    }) {
        errors.push(
            "modelos_prohibidos: lista de {patron: 'proveedor/modelo' con comodines, motivo}"
                .into(),
        );
    }
    if policy
        .get("familias_confirmacion_lanzamiento")
        .is_some_and(|families| {
            !families.as_array().is_some_and(|families| {
                families.iter().all(|family| {
                    family
                        .as_str()
                        .is_some_and(|family| !family.trim().is_empty())
                })
            })
        })
    {
        errors.push("familias_confirmacion_lanzamiento: lista de cadenas no vacías".into());
    }
    if !field(policy, "taxonomia")
        .as_object()
        .is_some_and(|taxonomy| !taxonomy.is_empty() && taxonomy.values().all(Value::is_array))
    {
        errors.push("taxonomia: objeto categoria -> lista de subcategorías".into());
    }
    percentage(
        field(policy, "reserva_orquestador_pct"),
        "reserva_orquestador_pct",
        &mut errors,
    );
    if let Some(minutes) = policy.get("reserva_libre_antes_reset_min")
        && !minutes.as_f64().is_some_and(|minutes| minutes >= 0.0)
    {
        errors.push("reserva_libre_antes_reset_min: debe ser un número mayor o igual que 0".into());
    }
    let selection = field(policy, "seleccion");
    for name in [
        "min_muestras",
        "calidad_minima",
        "margen_equivalencia",
        "gama_minima_sin_evidencia",
    ] {
        if exact_keys(&selection[name], CRITICALITIES).is_none() {
            errors.push(format!(
                "seleccion.{name}: debe definir {}",
                quoted_list(CRITICALITIES.iter().copied())
            ));
        }
    }
    if selection["gama_minima_sin_evidencia"]
        .as_object()
        .is_some_and(|tiers| tiers.values().any(|tier| !is_choice(tier, TIERS)))
    {
        errors.push(format!(
            "seleccion.gama_minima_sin_evidencia: valores en {}",
            quoted_list(TIERS.iter().copied())
        ));
    }
    if exact_keys(
        &selection["peso_fuente"],
        &["usuario", "objetiva", "revision", "orquestador"],
    )
    .is_none()
    {
        errors.push(
            "seleccion.peso_fuente: debe definir usuario, objetiva, revision y orquestador".into(),
        );
    }
    let causes = policy
        .get("escalado")
        .and_then(|escalation| escalation["causas"].as_object());
    if causes.is_none_or(Object::is_empty) {
        errors.push("escalado.causas: objeto causa -> {penaliza, accion}".into());
    }
    for (cause, rule) in causes.into_iter().flatten() {
        if let Some(penalizes) = rule.get("penaliza") {
            boolean(
                penalizes,
                &format!("escalado.causas.{cause}.penaliza"),
                &mut errors,
            );
        }
    }
    let exploration = field(policy, "exploracion");
    for name in ["habilitada", "requiere_verificable", "requiere_reversible"] {
        if let Some(flag) = exploration.get(name) {
            boolean(flag, &format!("exploracion.{name}"), &mut errors);
        }
    }
    if let Some(criticalities) = exploration.get("criticidades")
        && !subset(criticalities, &["baja", "media"])
    {
        errors.push(
            "exploracion.criticidades: nunca uses tareas alta/critica como experimento".into(),
        );
    }
    errors
}

fn keys(
    object: &Object,
    path: &str,
    required: &[&str],
    optional: &[&str],
    errors: &mut Vec<String>,
) {
    for name in object.keys() {
        if CREDENTIAL_KEY.is_match(name) {
            errors.push(format!(
                "{path}.{name}: no almacenes credenciales en la configuración"
            ));
        } else if !name.starts_with('_')
            && !required.contains(&name.as_str())
            && !optional.contains(&name.as_str())
        {
            errors.push(format!(
                "{path}.{name}: clave desconocida (¿errata?); las notas libres empiezan por '_'"
            ));
        }
    }
    for name in required {
        if !object.contains_key(*name) {
            errors.push(format!("{path}: falta '{name}'"));
        }
    }
}

fn field<'a>(object: &'a Object, name: &str) -> &'a Value {
    object.get(name).unwrap_or(&Value::Null)
}

fn exact_keys<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Object> {
    value.as_object().filter(|object| {
        object.len() == names.len() && names.iter().all(|name| object.contains_key(*name))
    })
}

fn nonempty_array(value: &Value) -> Option<&[Value]> {
    value
        .as_array()
        .filter(|array| !array.is_empty())
        .map(Vec::as_slice)
}

fn ids(objects: &[Value]) -> Vec<&Value> {
    objects
        .iter()
        .filter_map(Value::as_object)
        .map(|object| field(object, "id"))
        .collect()
}

fn includes<'a>(values: impl IntoIterator<Item = &'a Value>, target: &Value) -> bool {
    values.into_iter().any(|value| value == target)
}

fn duplicates(values: &[&Value]) -> bool {
    values
        .iter()
        .enumerate()
        .any(|(index, value)| includes(values[..index].iter().copied(), value))
}

fn is_choice(value: &Value, choices: &[&str]) -> bool {
    value.as_str().is_some_and(|value| choices.contains(&value))
}

fn subset(value: &Value, choices: &[&str]) -> bool {
    value
        .as_array()
        .is_some_and(|values| values.iter().all(|value| is_choice(value, choices)))
}

fn require_choice<'a>(
    value: &'a Value,
    choices: &[&str],
    path: &str,
    errors: &mut Vec<String>,
) -> Option<&'a str> {
    let valid = value.as_str().filter(|value| choices.contains(value));
    if valid.is_none() {
        errors.push(format!(
            "{path}: debe ser uno de {}",
            quoted_list(choices.iter().copied())
        ));
    }
    valid
}

fn boolean(value: &Value, path: &str, errors: &mut Vec<String>) {
    if !value.is_boolean() {
        errors.push(format!(
            "{path}: tipo no válido ({})",
            json_type_name(value)
        ));
    }
}

fn percentage(value: &Value, path: &str, errors: &mut Vec<String>) {
    match value.as_f64() {
        Some(number) if !(0.0..=100.0).contains(&number) => {
            errors.push(format!("{path}: debe estar entre 0 y 100"))
        }
        None => errors.push(format!(
            "{path}: tipo no válido ({})",
            json_type_name(value)
        )),
        _ => (),
    }
}

fn integer_range(value: &Value, minimum: u64, maximum: u64, path: &str, errors: &mut Vec<String>) {
    if !value
        .as_u64()
        .is_some_and(|value| (minimum..=maximum).contains(&value))
    {
        errors.push(format!("{path}: entero entre {minimum} y {maximum}"));
    }
}
