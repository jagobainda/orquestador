use axum::extract::State;
use axum::http::header::{ETAG, IF_MATCH};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::routing::{get, patch};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use orq_core::config::{self, parse_document, validate_provider_toggle};
use orq_engine::commands::capacity;
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::provider::set_enabled;
use orq_engine::providers::{ProviderAdapter, REGISTRY, generic};
use orq_engine::store::config::ConfigStoreError;
use orq_engine::store::paths::Overrides;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AppState, JsonBody, PathParam, Shared, blocking, body, path};
use crate::error::ApiError;

type Tagged = ([(HeaderName, String); 1], Json<Value>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Provider {
    id: String,
    name: String,
    color: &'static str,
    icon: &'static str,
    enabled: bool,
    verification: String,
    can_enable: bool,
    disabled_reason: Option<String>,
    quotas: Vec<Quota>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Quota {
    budget_id: String,
    remaining_pct: Option<f64>,
    blocked: bool,
    observed_at: Option<DateTime<Utc>>,
    source: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Toggle {
    enabled: bool,
}

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/providers", get(list))
        .route("/providers/{provider_id}", patch(toggle))
}

async fn list(State(state): State<Shared>) -> Result<Tagged, ApiError> {
    blocking(move || {
        let context = context(&state)?;
        Ok(tagged(
            context.document.revision.etag(),
            json!({"providers": providers(&context)?}),
        ))
    })
    .await
}

async fn toggle(
    State(state): State<Shared>,
    provider_id: PathParam<String>,
    headers: HeaderMap,
    request: JsonBody<Toggle>,
) -> Result<Tagged, ApiError> {
    let provider_id = path(provider_id)?;
    let Toggle { enabled } = body(request)?;
    let expected = headers
        .get(IF_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::PRECONDITION_REQUIRED,
                "revision_required",
                "Falta la revisión de la configuración.",
            )
        })?;
    blocking(move || {
        let current = context(&state)?;
        if current.document.revision.etag() != expected {
            return Err(ConfigStoreError::Conflict.into());
        }
        let outcome = set_enabled(&current, &provider_id, enabled)?;
        let provider = project_one(&current, &provider_id, outcome.enabled)?;
        Ok(tagged(
            outcome.revision.etag(),
            json!({"provider": provider}),
        ))
    })
    .await
}

fn context(state: &AppState) -> Result<CommandContext, ApiError> {
    Ok(CommandContext::load(
        &state.root,
        Overrides::default(),
        &REGISTRY,
    )?)
}

fn tagged(etag: String, body: Value) -> Tagged {
    ([(ETAG, etag)], Json(body))
}

fn providers(context: &CommandContext) -> Result<Vec<Provider>, ApiError> {
    let document = parse_document(&context.document.providers, "proveedores.json")
        .map_err(ConfigStoreError::Invalid)?;
    let observed = capacity::read(Some(&context.root.capacity())).unwrap_or_default();
    let observations = observed.get("presupuestos");
    Ok(context
        .config
        .providers
        .iter()
        .map(|provider| {
            let quotas = provider_quotas(context, &document, observations, &provider.id);
            project(context, provider, provider.enabled, quotas)
        })
        .collect())
}

fn project_one(
    context: &CommandContext,
    provider_id: &str,
    enabled: bool,
) -> Result<Provider, ApiError> {
    let provider = context
        .config
        .providers
        .iter()
        .find(|provider| provider.id == provider_id)
        .ok_or_else(ApiError::not_found)?;
    let document = parse_document(&context.document.providers, "proveedores.json")
        .map_err(ConfigStoreError::Invalid)?;
    let observed = capacity::read(Some(&context.root.capacity())).unwrap_or_default();
    let quotas = provider_quotas(
        context,
        &document,
        observed.get("presupuestos"),
        &provider.id,
    );
    Ok(project(context, provider, enabled, quotas))
}

fn provider_quotas(
    context: &CommandContext,
    document: &Value,
    observations: Option<&Value>,
    provider_id: &str,
) -> Vec<Quota> {
    document["presupuestos"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(budget_id, _)| budget_id)
        .filter(|budget_id| {
            context
                .config
                .budgets
                .get(*budget_id)
                .is_some_and(|budget| budget.provider == provider_id)
        })
        .map(|budget_id| {
            quota(
                budget_id,
                observations.and_then(|budgets| budgets.get(budget_id)),
            )
        })
        .collect()
}

fn project(
    context: &CommandContext,
    provider: &config::Provider,
    enabled: bool,
    quotas: Vec<Quota>,
) -> Provider {
    let descriptor = context
        .registry
        .provider_for(
            provider
                .integrations
                .iter()
                .map(|integration| integration.adaptador.as_str()),
        )
        .unwrap_or_else(|| generic::Adapter.descriptor());
    let disabled_reason =
        validate_provider_toggle(&provider.id, &provider.verification_state, true).err();
    Provider {
        id: provider.id.clone(),
        name: provider.name.as_str().unwrap_or(&provider.id).to_owned(),
        color: descriptor.color,
        icon: descriptor.icon,
        enabled,
        verification: provider.verification_state.clone(),
        can_enable: disabled_reason.is_none(),
        disabled_reason,
        quotas,
    }
}

fn quota(budget_id: &str, observation: Option<&Value>) -> Quota {
    let field = |key: &str| observation.and_then(|observation| observation.get(key));
    Quota {
        budget_id: budget_id.to_owned(),
        remaining_pct: field("restante_pct").and_then(Value::as_f64),
        blocked: field("bloqueado").and_then(Value::as_bool) == Some(true),
        observed_at: field("hora")
            .and_then(Value::as_str)
            .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
            .map(|time| time.with_timezone(&Utc)),
        source: field("fuente").and_then(Value::as_str).map(str::to_owned),
    }
}
