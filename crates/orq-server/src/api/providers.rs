use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::header::{ETAG, IF_MATCH};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::routing::{get, patch};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use orq_core::config::{self, find_provider, parse_document, validate_provider_toggle};
use orq_core::selection::{EvaluationSource, StatisticsRow};
use orq_engine::commands::capacity;
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::provider::set_enabled;
use orq_engine::providers::{ProviderAdapter, REGISTRY, generic};
use orq_engine::selection_queries::model_statistics;
use orq_engine::store::config::ConfigStoreError;
use orq_engine::store::paths::Overrides;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value, json};

use super::{AppState, JsonBody, PathParam, Shared, blocking, body, path};
use crate::error::ApiError;

type Tagged = ([(HeaderName, String); 1], Json<Value>);

const ORCHESTRATOR_PROVIDER: &str = "claude";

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
pub(super) struct OrchestratorModel {
    pub(super) id: String,
    name: String,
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Stat {
    provider: String,
    model: String,
    version: Option<String>,
    category: String,
    tasks: usize,
    n_eff: f64,
    mean: f64,
    lcb: f64,
    reliability: Option<f64>,
    median_duration_s: Option<Number>,
    median_quota: Map<String, Value>,
    average_complexity: Option<f64>,
    contradictions: usize,
    sources: Vec<EvaluationSource>,
    operational_failures: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Toggle {
    enabled: bool,
}

#[derive(Deserialize)]
struct StatsFilter {
    provider: Option<String>,
    model: Option<String>,
    category: Option<String>,
}

impl From<StatisticsRow> for Stat {
    fn from(row: StatisticsRow) -> Self {
        Self {
            provider: row.provider,
            model: row.model,
            version: row.version,
            category: row.category,
            tasks: row.profile.task_count,
            n_eff: row.profile.effective_samples,
            mean: row.profile.mean,
            lcb: row.profile.lower_bound,
            reliability: row.profile.reliability,
            median_duration_s: row.profile.median_duration_seconds,
            median_quota: row.profile.median_quota,
            average_complexity: row.mean_complexity,
            contradictions: row.contradictions,
            sources: row.sources,
            operational_failures: row.operational_failures,
        }
    }
}

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/providers", get(list))
        .route("/providers/{provider_id}", patch(toggle))
        .route("/stats", get(stats))
        .route("/orchestrator-models", get(models))
}

async fn list(State(state): State<Shared>) -> Result<Tagged, ApiError> {
    blocking(move || {
        let context = context(&state)?;
        Ok(tagged(&context, json!({"providers": providers(&context)?})))
    })
    .await
}

async fn models(State(state): State<Shared>) -> Result<Json<Value>, ApiError> {
    let models = blocking(move || orchestrator_models(&state)).await?;
    let default_model = models.first().map(|model| model.id.clone());
    Ok(Json(
        json!({"models": models, "defaultModel": default_model}),
    ))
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
        set_enabled(&current, &provider_id, enabled)?;
        let updated = context(&state)?;
        let provider = providers(&updated)?
            .into_iter()
            .find(|provider| provider.id == provider_id)
            .ok_or_else(ApiError::not_found)?;
        Ok(tagged(&updated, json!({"provider": provider})))
    })
    .await
}

async fn stats(
    State(state): State<Shared>,
    filter: Result<Query<StatsFilter>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(filter) = filter.map_err(ApiError::rejected)?;
    blocking(move || {
        let rows: Vec<Stat> = model_statistics(
            &context(&state)?,
            filter.provider.as_deref(),
            filter.model.as_deref(),
            filter.category.as_deref(),
        )?
        .into_iter()
        .map(Stat::from)
        .collect();
        Ok(Json(json!({"rows": rows})))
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

pub(super) fn orchestrator_models(state: &AppState) -> Result<Vec<OrchestratorModel>, ApiError> {
    let context = context(state)?;
    let Some(provider) = find_provider(&context.config, ORCHESTRATOR_PROVIDER)
        .ok()
        .filter(|provider| provider.enabled)
    else {
        return Ok(Vec::new());
    };
    Ok(provider
        .models
        .iter()
        .filter(|model| model.enabled)
        .map(|model| OrchestratorModel {
            id: model.id.clone(),
            name: model.id.clone(),
        })
        .collect())
}

fn tagged(context: &CommandContext, body: Value) -> Tagged {
    ([(ETAG, context.document.revision.etag())], Json(body))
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
            let quotas = document["presupuestos"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(budget_id, _)| budget_id)
                .filter(|budget_id| {
                    context
                        .config
                        .budgets
                        .get(*budget_id)
                        .is_some_and(|budget| budget.provider == provider.id)
                })
                .map(|budget_id| {
                    quota(
                        budget_id,
                        observations.and_then(|budgets| budgets.get(budget_id)),
                    )
                })
                .collect();
            project(context, provider, quotas)
        })
        .collect())
}

fn project(context: &CommandContext, provider: &config::Provider, quotas: Vec<Quota>) -> Provider {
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
        enabled: provider.enabled,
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
