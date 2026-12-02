use std::path::{Component, Path, PathBuf, Prefix};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use orq_core::projection::Project;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{AppState, JsonBody, PathParam, Shared, blocking, body, path};
use crate::error::ApiError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenProject {
    path: String,
}

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/projects", get(list).post(open))
        .route("/projects/pick", post(pick))
        .route("/projects/{project_id}/runs", get(runs))
}

async fn list(State(state): State<Shared>) -> Result<Json<Value>, ApiError> {
    let projects = blocking(move || Ok(state.store().list_projects()?)).await?;
    Ok(Json(json!({"projects": projects})))
}

async fn open(
    State(state): State<Shared>,
    request: JsonBody<OpenProject>,
) -> Result<Json<Value>, ApiError> {
    let OpenProject { path } = body(request)?;
    let project = blocking(move || record(&state, Path::new(&path))).await?;
    Ok(Json(json!({"project": project})))
}

async fn pick(State(state): State<Shared>) -> Result<Json<Value>, ApiError> {
    let picker = state
        .folder_picker
        .clone()
        .ok_or_else(ApiError::not_found)?;
    let project = blocking(move || {
        picker
            .pick_folder()
            .map(|path| record(&state, &path))
            .transpose()
    })
    .await?;
    Ok(Json(json!({"project": project})))
}

async fn runs(
    State(state): State<Shared>,
    project_id: PathParam<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let project_id = path(project_id)?;
    let runs = blocking(move || {
        let store = state.store();
        store.project(project_id)?.ok_or_else(ApiError::not_found)?;
        Ok(store.list_runs(project_id)?)
    })
    .await?;
    Ok(Json(json!({"runs": runs})))
}

fn record(state: &AppState, path: &Path) -> Result<Project, ApiError> {
    let directory = local_directory(path)?;
    let directory = directory.to_str().ok_or_else(invalid_path)?;
    Ok(state.store().open_project(directory)?)
}

pub(super) fn local_directory(path: &Path) -> Result<PathBuf, ApiError> {
    let names_stream = path.components().any(
        |component| matches!(component, Component::Normal(name) if name.to_string_lossy().contains(':')),
    );
    if !path.is_absolute() || !on_local_drive(path) || names_stream {
        return Err(invalid_path());
    }
    let canonical = path.canonicalize().map_err(|_| invalid_path())?;
    if !canonical.is_dir() || !on_local_drive(&canonical) {
        return Err(invalid_path());
    }
    Ok(match drive(&canonical) {
        Some(letter) => {
            let mut plain = PathBuf::from(format!("{}:\\", char::from(letter)));
            plain.extend(canonical.components().skip(2));
            plain
        }
        None => canonical,
    })
}

fn on_local_drive(path: &Path) -> bool {
    !cfg!(windows) || drive(path).is_some()
}

fn drive(path: &Path) -> Option<u8> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter),
            _ => None,
        },
        _ => None,
    }
}

fn invalid_path() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_path",
        "La ruta no es una carpeta local válida.",
    )
}
