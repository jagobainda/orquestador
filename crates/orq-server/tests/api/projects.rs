use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Method, StatusCode};
use orq_server::FolderPicker;
use serde_json::{Value, json};

use crate::{App, UNKNOWN_ID};

struct ScriptedPicker(Mutex<Vec<Option<PathBuf>>>);

impl FolderPicker for ScriptedPicker {
    fn pick_folder(&self) -> Option<PathBuf> {
        self.0.lock().unwrap().remove(0)
    }
}

fn plain(path: &std::path::Path) -> String {
    let canonical = path.canonicalize().unwrap();
    let text = canonical.to_str().unwrap();
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn projects_are_recorded_by_canonical_path_and_listed_most_recent_first() {
    let app = App::new().await;
    let capabilities = app.get("/api/v1/capabilities").await;
    assert_eq!(capabilities.status, StatusCode::OK);
    assert_eq!(capabilities.headers["cache-control"], "no-store");
    assert_eq!(capabilities.json(), json!({"nativeFolderPicker": false}));
    assert_eq!(
        app.get("/api/v1/projects").await.json(),
        json!({"projects": []})
    );

    let (first, first_dir) = app.project("primero ñ", &[]).await;
    let (second, _) = app.project("segundo", &[]).await;
    let indirect = first_dir.join("..").join("primero ñ").join(".");
    let reopened = app
        .post("/api/v1/projects", json!({"path": indirect}))
        .await
        .json();
    assert_eq!(reopened["project"]["id"], first.as_str());
    assert_eq!(reopened["project"]["path"], plain(&first_dir).as_str());
    assert!(reopened["project"]["lastOpenedAt"].is_string());

    let listed = app.get("/api/v1/projects").await.json();
    let ids: Vec<&str> = listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [first.as_str(), second.as_str()]);

    let runs = app.get(&format!("/api/v1/projects/{first}/runs")).await;
    assert_eq!(runs.status, StatusCode::OK);
    assert_eq!(runs.json(), json!({"runs": []}));
    for uri in [
        format!("/api/v1/projects/{UNKNOWN_ID}/runs"),
        "/api/v1/projects/no-es-uuid/runs".to_owned(),
        "/api/v1/desconocido".to_owned(),
    ] {
        app.get(&uri)
            .await
            .assert_error(StatusCode::NOT_FOUND, "not_found");
    }
    app.post("/api/v1/projects/pick", Value::Null)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
}

#[tokio::test(flavor = "multi_thread")]
async fn unsafe_or_missing_project_paths_are_rejected() {
    let app = App::new().await;
    let (_, directory) = app.project("proyecto", &[]).await;
    let file = directory.join("fake-claude.txt");
    let stream = format!("{}::$INDEX_ALLOCATION", directory.display());
    let named_stream = format!("{}:oculto", file.display());
    let missing = directory.join("no-existe");
    let drive_relative = directory.to_str().unwrap().replacen(":\\", ":", 1);
    for path in [
        r"\\servidor\recurso\proyecto",
        r"\\?\UNC\servidor\recurso\proyecto",
        r"\\.\C:\Windows",
        r"\\.\PhysicalDrive0",
        r"\\?\Volume{00000000-0000-0000-0000-000000000000}\proyecto",
        r"\\?\GLOBALROOT\Device\HarddiskVolume1",
        "proyecto",
        r".\proyecto",
        "",
        drive_relative.as_str(),
        stream.as_str(),
        named_stream.as_str(),
        file.to_str().unwrap(),
        missing.to_str().unwrap(),
    ] {
        let reply = app.post("/api/v1/projects", json!({"path": path})).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path}: {}",
            String::from_utf8_lossy(&reply.body)
        );
        reply.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_path");
    }
    assert_eq!(
        app.get("/api/v1/projects").await.json()["projects"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let verbatim = format!(r"\\?\{}", directory.display());
    let accepted = app
        .post("/api/v1/projects", json!({"path": verbatim}))
        .await;
    assert_eq!(accepted.status, StatusCode::OK);
    assert_eq!(
        accepted.json()["project"]["path"],
        plain(&directory).as_str()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_mutations_are_rejected_with_contract_errors() {
    let app = App::new().await;
    for body in [
        json!({"path": "C:\\", "extra": true}),
        json!({"ruta": "C:\\"}),
        json!({"path": 7}),
        json!([]),
    ] {
        app.post("/api/v1/projects", body)
            .await
            .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    let untyped = app.request(Method::POST, "/api/v1/projects");
    app.send(untyped, json!({"path": "C:\\"}).to_string())
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    let truncated = app
        .request(Method::POST, "/api/v1/projects")
        .header(CONTENT_TYPE, "application/json");
    app.send(truncated, "{\"path\":")
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    let oversized = app
        .request(Method::POST, "/api/v1/projects")
        .header(CONTENT_TYPE, "application/json");
    app.send(
        oversized,
        Body::from(json!({"path": "x".repeat(1024 * 1024)}).to_string()),
    )
    .await
    .assert_error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large");
}

#[tokio::test(flavor = "multi_thread")]
async fn native_picker_records_the_chosen_folder_or_reports_a_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let chosen = dir.path().join("elegido");
    fs::create_dir_all(&chosen).unwrap();
    let picker = ScriptedPicker(Mutex::new(vec![
        Some(chosen.clone()),
        None,
        Some(PathBuf::from(r"\\servidor\recurso")),
    ]));
    let app = App::open(dir, Some(Arc::new(picker)))
        .await
        .map_err(|(_, error)| error)
        .unwrap();
    assert_eq!(
        app.get("/api/v1/capabilities").await.json(),
        json!({"nativeFolderPicker": true})
    );
    let pick = || async {
        app.send(
            app.request(Method::POST, "/api/v1/projects/pick"),
            Body::empty(),
        )
        .await
    };
    let picked = pick().await;
    assert_eq!(picked.status, StatusCode::OK);
    assert_eq!(picked.json()["project"]["path"], plain(&chosen).as_str());
    let canceled = pick().await;
    assert_eq!(canceled.status, StatusCode::OK);
    assert_eq!(canceled.json(), json!({"project": null}));
    pick()
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_path");
}
