use std::fs;
use std::path::Path;

use axum::body::Body;
use axum::http::header::{ETAG, HOST, IF_MATCH, ORIGIN};
use axum::http::{Method, Request, StatusCode};
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::provider::set_enabled;
use orq_engine::commands::record::record;
use orq_engine::providers::REGISTRY;
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::paths::Overrides;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{App, Reply, data_dir, data_root};

const PROVIDERS: &str = "/api/v1/providers";
const ORCHESTRATOR_MODELS: &str = "/api/v1/orchestrator-models";

fn configured() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut providers: Value = serde_json::from_str(DEFAULT_PROVIDERS).unwrap();
    let kimi = providers["proveedores"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|provider| provider["id"] == "kimi")
        .unwrap();
    kimi["habilitado"] = false.into();
    kimi["estado_verificacion"] = "pendiente".into();
    let data = data_dir(dir.path());
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join("proveedores.json"),
        serde_json::to_string_pretty(&providers).unwrap(),
    )
    .unwrap();
    fs::write(data.join("politica.json"), DEFAULT_POLICY).unwrap();
    dir
}

async fn open(dir: TempDir) -> App {
    App::open(dir, None)
        .await
        .map_err(|(_, error)| error)
        .unwrap()
}

fn context(base: &Path) -> CommandContext {
    CommandContext::load(&data_root(base), Overrides::default(), &REGISTRY).unwrap()
}

fn etag(reply: &Reply) -> String {
    let etag = reply.headers[ETAG].to_str().unwrap();
    assert!(etag.starts_with('"') && etag.ends_with('"') && etag.len() > 2);
    etag.to_owned()
}

fn provider<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|provider| provider["id"] == id)
        .unwrap()
}

fn budget_ids(provider: &Value) -> Vec<&str> {
    provider["quotas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|quota| quota["budgetId"].as_str().unwrap())
        .collect()
}

async fn toggle(app: &App, id: &str, revision: Option<&str>, body: Value) -> Reply {
    let mut builder = app
        .request(Method::PATCH, &format!("{PROVIDERS}/{id}"))
        .header("content-type", "application/json");
    if let Some(revision) = revision {
        builder = builder.header(IF_MATCH, revision);
    }
    app.send(builder, body.to_string()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn providers_list_configuration_and_cached_quota_observations() {
    let app = open(configured()).await;
    let listed = app.get(PROVIDERS).await;
    assert_eq!(listed.status, StatusCode::OK);
    let revision = etag(&listed);
    let list = listed.json();
    let ids: Vec<&str> = list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["claude", "codex", "kimi", "antigravity"]);
    let claude = provider(&list, "claude");
    let descriptor = REGISTRY
        .descriptors()
        .find(|descriptor| descriptor.id == "claude")
        .unwrap();
    assert_eq!(
        *claude,
        json!({
            "id": "claude",
            "name": "Claude Code",
            "color": descriptor.color,
            "icon": descriptor.icon,
            "enabled": true,
            "verification": "verificado",
            "canEnable": true,
            "disabledReason": null,
            "quotas": [{
                "budgetId": "claude-suscripcion",
                "remainingPct": null,
                "blocked": false,
                "observedAt": null,
                "source": null,
            }],
        })
    );
    let kimi = provider(&list, "kimi");
    assert_eq!(kimi["enabled"], false);
    assert_eq!(kimi["verification"], "pendiente");
    assert_eq!(kimi["canEnable"], false);
    assert!(kimi["disabledReason"].as_str().unwrap().contains("kimi"));
    assert_eq!(
        budget_ids(provider(&list, "antigravity")),
        ["antigravity-gemini", "antigravity-argon", "antigravity-3p"]
    );

    let cache = json!({"presupuestos": {
        "claude-suscripcion": {"restante_pct": 91.5, "bloqueado": false, "fuente": "claude-usage",
                               "hora": "2026-12-02T18:00:00+01:00", "ventanas": []},
        "antigravity-3p": {"restante_pct": 0, "bloqueado": true, "fuente": "manual: usuario", "hora": "ayer"},
        "desconocido": {"restante_pct": 5},
    }});
    fs::write(app.data().join("capacity.json"), cache.to_string()).unwrap();
    let observed = app.get(PROVIDERS).await;
    assert_eq!(etag(&observed), revision);
    let observed = observed.json();
    assert_eq!(
        provider(&observed, "claude")["quotas"],
        json!([{
            "budgetId": "claude-suscripcion",
            "remainingPct": 91.5,
            "blocked": false,
            "observedAt": "2026-12-02T17:00:00Z",
            "source": "claude-usage",
        }])
    );
    assert_eq!(
        provider(&observed, "antigravity")["quotas"][2],
        json!({
            "budgetId": "antigravity-3p",
            "remainingPct": 0.0,
            "blocked": true,
            "observedAt": null,
            "source": "manual: usuario",
        })
    );
    fs::write(app.data().join("capacity.json"), "no es json").unwrap();
    assert_eq!(app.get(PROVIDERS).await.json(), list);
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_toggle_requires_the_current_revision() {
    let app = open(configured()).await;
    let revision = etag(&app.get(PROVIDERS).await);
    let disable = json!({"enabled": false});
    toggle(&app, "codex", None, disable.clone())
        .await
        .assert_error(StatusCode::PRECONDITION_REQUIRED, "revision_required");
    toggle(&app, "codex", Some("\"27ce\""), disable.clone())
        .await
        .assert_error(StatusCode::CONFLICT, "revision_conflict");
    toggle(&app, "inexistente", Some(&revision), disable.clone())
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
    toggle(&app, "kimi", Some(&revision), json!({"enabled": true}))
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "provider_unverified");
    for body in [
        json!({"enabled": false, "extra": 1}),
        json!({"enabled": "no"}),
        json!({}),
    ] {
        toggle(&app, "codex", Some(&revision), body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    assert_eq!(etag(&app.get(PROVIDERS).await), revision);

    let disabled = toggle(&app, "codex", Some(&revision), disable.clone()).await;
    assert_eq!(disabled.status, StatusCode::OK);
    let next = etag(&disabled);
    assert_ne!(next, revision);
    let body = disabled.json();
    assert_eq!(body["provider"]["id"], "codex");
    assert_eq!(body["provider"]["enabled"], false);
    assert_eq!(body["provider"]["canEnable"], true);
    let listed = app.get(PROVIDERS).await;
    assert_eq!(etag(&listed), next);
    assert_eq!(*provider(&listed.json(), "codex"), body["provider"]);
    let stored: Value =
        serde_json::from_str(&fs::read_to_string(app.data().join("proveedores.json")).unwrap())
            .unwrap();
    let enabled: Vec<bool> = stored["proveedores"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["habilitado"].as_bool().unwrap())
        .collect();
    assert_eq!(enabled, [true, false, false, true]);

    toggle(&app, "codex", Some(&revision), json!({"enabled": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "revision_conflict");
    let unchanged = toggle(&app, "codex", Some(&next), disable.clone()).await;
    assert_eq!(unchanged.status, StatusCode::OK);
    assert_eq!(etag(&unchanged), next);

    set_enabled(&context(app.dir.path()), "codex", true).unwrap();
    toggle(&app, "claude", Some(&next), disable.clone())
        .await
        .assert_error(StatusCode::CONFLICT, "revision_conflict");
    let reloaded = app.get(PROVIDERS).await;
    assert_eq!(etag(&reloaded), revision);
    assert_eq!(provider(&reloaded.json(), "codex")["enabled"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn stats_map_history_rows_to_the_wire_names() {
    let app = open(configured()).await;
    let empty = app.get("/api/v1/stats").await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.json(), json!({"rows": []}));

    let context = context(app.dir.path());
    let row = |value: Value| value.as_object().unwrap().clone();
    record(&context, "ejecucion", row(json!({"id": "E1", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}))).unwrap();
    record(&context, "tarea", row(json!({"ejecucion_id": "E1", "id": "T1", "rol": "implementacion", "categorias": ["implementacion"], "complejidad": 3, "criticidad": "media"}))).unwrap();
    let assignment = record(&context, "asignacion", row(json!({"ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "codex", "modelo": "gpt-6.2-sol", "adaptador": "codex-cli"}))).unwrap()["asignacion_id"].clone();
    record(
        &context,
        "cierre",
        row(json!({"asignacion_id": assignment, "estado": "terminado", "duracion_s": 12.5})),
    )
    .unwrap();
    record(&context, "evaluacion", row(json!({"asignacion_id": assignment, "fuente": "objetiva", "confianza": 0.9, "resultado": "exito"}))).unwrap();
    drop(context);

    let stats = app.get("/api/v1/stats").await.json();
    let rows = stats["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let stat = rows[0].as_object().unwrap();
    let keys: Vec<&str> = stat.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "provider",
            "model",
            "version",
            "category",
            "tasks",
            "nEff",
            "mean",
            "lcb",
            "reliability",
            "medianDurationS",
            "medianQuota",
            "averageComplexity",
            "contradictions",
            "sources",
            "operationalFailures"
        ]
    );
    assert_eq!(stat["provider"], "codex");
    assert_eq!(stat["model"], "gpt-6.2-sol");
    assert_eq!(stat["category"], "implementacion");
    assert_eq!(stat["tasks"], 1);
    assert_eq!(stat["medianDurationS"], 12.5);
    assert_eq!(stat["averageComplexity"], 3.0);
    assert_eq!(stat["sources"], json!(["objetiva"]));
    assert_eq!(stat["operationalFailures"], 0);
    assert!(stat["mean"].is_number() && stat["lcb"].is_number() && stat["nEff"].is_number());
    assert!(stat["medianQuota"].is_object());

    for (query, expected) in [
        (
            "provider=codex&model=gpt-6.2-sol&category=implementacion",
            1,
        ),
        ("provider=claude", 0),
        ("model=otro", 0),
        ("category=revision", 0),
    ] {
        let filtered = app.get(&format!("/api/v1/stats?{query}")).await.json();
        assert_eq!(
            filtered["rows"].as_array().unwrap().len(),
            expected,
            "{query}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn orchestrator_models_follow_the_enabled_claude_configuration() {
    let app = App::new().await;
    let models = app.get(ORCHESTRATOR_MODELS).await;
    assert_eq!(models.status, StatusCode::OK);
    assert_eq!(
        models.json(),
        json!({
            "models": [
                {"id": "claude-opus-5-5", "name": "claude-opus-5-5"},
                {"id": "claude-sonnet-5-5", "name": "claude-sonnet-5-5"},
                {"id": "claude-haiku-5-5", "name": "claude-haiku-5-5"},
                {"id": "claude-fable-5-2", "name": "claude-fable-5-2"},
            ],
            "defaultModel": "claude-opus-5-5",
        })
    );

    let path = app.data().join("proveedores.json");
    let mut providers: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let claude = providers["proveedores"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|provider| provider["id"] == "claude")
        .unwrap();
    let models = claude["modelos"].as_array_mut().unwrap();
    models.swap(0, 1);
    models[3]["habilitado"] = false.into();
    fs::write(&path, serde_json::to_string_pretty(&providers).unwrap()).unwrap();
    let listed = app.get(ORCHESTRATOR_MODELS).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.json());
    assert_eq!(
        listed.json(),
        json!({
            "models": [
                {"id": "claude-sonnet-5-5", "name": "claude-sonnet-5-5"},
                {"id": "claude-opus-5-5", "name": "claude-opus-5-5"},
                {"id": "claude-haiku-5-5", "name": "claude-haiku-5-5"},
            ],
            "defaultModel": "claude-sonnet-5-5",
        })
    );

    let claude = context(app.dir.path());
    set_enabled(&claude, "claude", false).unwrap();
    assert_eq!(
        app.get(ORCHESTRATOR_MODELS).await.json(),
        json!({"models": [], "defaultModel": null})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn orchestrator_models_and_active_runs_require_the_session() {
    let app = App::new().await;
    for uri in [ORCHESTRATOR_MODELS, "/api/v1/active-runs"] {
        let builder = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header(HOST, format!("127.0.0.1:{}", app.port))
            .header(ORIGIN, app.origin());
        assert_eq!(
            app.send(builder, Body::empty()).await.status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(app.get(uri).await.status, StatusCode::OK);
    }
    assert_eq!(
        app.get("/api/v1/active-run").await.status,
        StatusCode::NOT_FOUND
    );
}
