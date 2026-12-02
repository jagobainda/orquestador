use std::fs;

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, ETAG, IF_MATCH};
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{App, Reply, UNKNOWN_ID};

const PREVIEW: &str = "/api/v1/data/import/preview";
const PROVIDERS: &str = "/api/v1/providers";

async fn preview(app: &App, kind: &str, archive: Vec<u8>) -> Reply {
    let builder = app
        .request(Method::POST, PREVIEW)
        .header(CONTENT_TYPE, kind);
    app.send(builder, Body::from(archive)).await
}

async fn staged(app: &App, archive: &[u8]) -> String {
    let reply = preview(app, "application/zip", archive.to_vec()).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["willReplace"], true);
    assert_eq!(body["sqliteUserVersion"], 3);
    assert_eq!(body.as_object().unwrap().len(), 3);
    let id = body["importId"].as_str().unwrap();
    assert!(Uuid::parse_str(id).is_ok());
    id.to_owned()
}

async fn commit(app: &App, import_id: &str, body: Value) -> Reply {
    app.post(&format!("/api/v1/data/import/{import_id}/commit"), body)
        .await
}

async fn codex_enabled(app: &App) -> bool {
    app.get(PROVIDERS).await.json()["providers"][1]["enabled"]
        .as_bool()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn export_round_trips_through_a_previewed_and_confirmed_import() {
    let app = App::new().await;
    let exported = app.get("/api/v1/data/export").await;
    assert_eq!(exported.status, StatusCode::OK);
    assert_eq!(exported.headers[CONTENT_TYPE], "application/zip");
    assert_eq!(exported.headers[CACHE_CONTROL], "no-store");
    let disposition = exported.headers[CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment; filename=\"") && disposition.ends_with(".zip\""));
    assert!(exported.body.starts_with(b"PK"));
    let archive = exported.body;

    preview(&app, "application/json", archive.clone())
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    preview(&app, "application/zip", b"no es un zip".to_vec())
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_data");
    preview(&app, "application/zip", vec![0; 2 * 1024 * 1024])
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_data");

    let stale = staged(&app, &archive).await;
    for body in [
        json!({"confirmed": false}),
        json!({}),
        json!({"confirmed": true, "x": 1}),
    ] {
        commit(&app, &stale, body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    commit(&app, UNKNOWN_ID, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "import_stale");
    commit(&app, "no-es-uuid", json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");

    let revision = app.get(PROVIDERS).await.headers[ETAG].clone();
    let disable = app
        .request(Method::PATCH, &format!("{PROVIDERS}/codex"))
        .header(CONTENT_TYPE, "application/json")
        .header(IF_MATCH, revision);
    let disabled = app
        .send(disable, json!({"enabled": false}).to_string())
        .await;
    assert_eq!(disabled.status, StatusCode::OK);
    assert!(!codex_enabled(&app).await);
    commit(&app, &stale, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "import_stale");
    assert!(!codex_enabled(&app).await);
    assert!(!app.data().join("backups").exists());

    let replaced = staged(&app, &archive).await;
    let current = staged(&app, &archive).await;
    assert_ne!(replaced, current);
    commit(&app, &replaced, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "import_stale");
    let committed = commit(&app, &current, json!({"confirmed": true})).await;
    assert_eq!(committed.status, StatusCode::NO_CONTENT);
    assert!(committed.body.is_empty());
    assert!(codex_enabled(&app).await);
    let generations: Vec<_> = fs::read_dir(app.data().join("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    assert_eq!(generations.len(), 1);
    assert!(generations[0].join("backup.json").is_file());
    commit(&app, &current, json!({"confirmed": true}))
        .await
        .assert_error(StatusCode::CONFLICT, "import_stale");

    let again = app.get("/api/v1/data/export").await;
    assert_eq!(again.status, StatusCode::OK);
    staged(&app, &again.body).await;
}
