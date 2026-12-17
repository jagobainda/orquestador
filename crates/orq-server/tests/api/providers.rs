use std::fs;
use std::path::Path;

use axum::body::Body;
use axum::http::header::{ETAG, HOST, IF_MATCH, ORIGIN};
use axum::http::{Method, Request, StatusCode};
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::provider::set_enabled;
use orq_engine::providers::REGISTRY;
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::paths::Overrides;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{App, Reply, data_dir, data_root};

const PROVIDERS: &str = "/api/v1/providers";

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
    App::open(dir).await.map_err(|(_, error)| error).unwrap()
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
async fn providers_require_the_session_and_nothing_else_is_served() {
    let app = App::new().await;
    let anonymous = Request::builder()
        .method(Method::GET)
        .uri(PROVIDERS)
        .header(HOST, format!("127.0.0.1:{}", app.port))
        .header(ORIGIN, app.origin());
    app.send(anonymous, Body::empty())
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "authentication_required");
    assert_eq!(app.get(PROVIDERS).await.status, StatusCode::OK);
    for uri in [
        "/api/v1/capabilities",
        "/api/v1/active-runs",
        "/api/v1/orchestrator-models",
        "/api/v1/stats",
        "/api/v1/projects",
        "/api/v1/runs",
        "/api/v1/data/export",
    ] {
        app.get(uri)
            .await
            .assert_error(StatusCode::NOT_FOUND, "not_found");
    }
    for method in [Method::POST, Method::PUT, Method::DELETE] {
        let status = app
            .send(app.request(method.clone(), PROVIDERS), Body::empty())
            .await
            .status;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_toggles_keep_mutation_response_and_etag_consistent() {
    let app = open(configured()).await;
    let cache = json!({"presupuestos": {
        "codex-suscripcion": {
            "restante_pct": 75.0,
            "bloqueado": false,
            "fuente": "codex-app-server",
            "hora": "2026-12-02T17:00:00Z",
            "ventanas": []
        }
    }});
    fs::write(app.data().join("capacity.json"), cache.to_string()).unwrap();

    let revision = etag(&app.get(PROVIDERS).await);
    let (first, second) = tokio::join!(
        toggle(&app, "codex", Some(&revision), json!({"enabled": false})),
        toggle(&app, "claude", Some(&revision), json!({"enabled": false})),
    );
    let (winner, loser, winner_id) = if first.status == StatusCode::OK {
        (first, second, "codex")
    } else {
        (second, first, "claude")
    };
    assert_eq!(winner.status, StatusCode::OK);
    loser.assert_error(StatusCode::CONFLICT, "revision_conflict");

    let next = etag(&winner);
    assert_ne!(next, revision);
    let winner_provider = winner.json()["provider"].clone();
    assert_eq!(winner_provider["id"], winner_id);
    assert_eq!(winner_provider["enabled"], false);
    if winner_id == "codex" {
        assert_eq!(winner_provider["quotas"][0]["remainingPct"], 75.0);
    }

    let listed = app.get(PROVIDERS).await;
    assert_eq!(etag(&listed), next);
    assert_eq!(*provider(&listed.json(), winner_id), winner_provider);
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_errors_reach_the_client_redacted() {
    let dir = configured();
    let secret = "sk-ABCDEFGHIJKLMNOP";
    let mut policy: Value = serde_json::from_str(DEFAULT_POLICY).unwrap();
    policy["escalado"]["causas"][secret] = json!({"penaliza": "no", "accion": "escalar"});
    fs::write(
        data_dir(dir.path()).join("politica.json"),
        policy.to_string(),
    )
    .unwrap();
    let app = open(dir).await;

    let reply = app.get(PROVIDERS).await;

    reply.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_data");
    let body = reply.json();
    assert_eq!(body.as_object().unwrap().len(), 1);
    assert_eq!(body["error"].as_object().unwrap().len(), 2);
    let message = body["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("escalado.causas.[redactado].penaliza: tipo no válido (cadena)"),
        "{message}"
    );
    assert!(!message.contains(secret), "{message}");
}
