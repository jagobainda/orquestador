use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use orq_engine::providers::REGISTRY;
use orq_engine::store::portable::{self, ARCHIVE_LIMIT, StagedImport};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Confirmation, JsonBody, PathParam, Shared, blocking, confirmed, locked, path};
use crate::error::ApiError;

const ZIP: &str = "application/zip";
const PREVIEW_LIFETIME: Duration = Duration::from_secs(10 * 60);

pub(super) struct Preview {
    id: Uuid,
    staged: StagedImport,
}

pub(super) fn routes() -> Router<Shared> {
    let archive_limit = usize::try_from(ARCHIVE_LIMIT).unwrap_or(usize::MAX);
    Router::new()
        .route("/data/export", get(export))
        .route(
            "/data/import/preview",
            post(preview).layer(DefaultBodyLimit::max(archive_limit)),
        )
        .route("/data/import/{import_id}/commit", post(commit))
}

async fn export(State(state): State<Shared>) -> Result<impl IntoResponse, ApiError> {
    let archive = blocking(move || {
        let lock = state.root.lock_exclusive().map_err(ApiError::internal)?;
        Ok(portable::export(
            &lock,
            &state.root,
            &REGISTRY.validation(),
        )?)
    })
    .await?;
    let headers = [
        (CONTENT_TYPE, ZIP),
        (
            CONTENT_DISPOSITION,
            "attachment; filename=\"orquestador-datos.zip\"",
        ),
    ];
    Ok((headers, archive))
}

async fn preview(
    State(state): State<Shared>,
    headers: HeaderMap,
    archive: Result<Bytes, BytesRejection>,
) -> Result<Json<Value>, ApiError> {
    if headers.get(CONTENT_TYPE).is_none_or(|kind| kind != ZIP) {
        return Err(ApiError::invalid_request("Se esperaba un archivo ZIP."));
    }
    let archive = archive.map_err(ApiError::rejected)?;
    let id = Uuid::new_v4();
    let shared = Arc::clone(&state);
    let preview = blocking(move || {
        let lock = portable::lock_shared(&shared.root).map_err(ApiError::internal)?;
        let staged = portable::stage_import(&lock, &shared.root, &archive, &REGISTRY.validation())?;
        drop(lock);
        let preview = json!({
            "importId": id,
            "willReplace": staged.will_replace(),
            "sqliteUserVersion": staged.manifest().sqlite_user_version,
        });
        *locked(&shared.import) = Some(Preview { id, staged });
        Ok(Json(preview))
    })
    .await?;
    tokio::spawn(async move {
        tokio::time::sleep(PREVIEW_LIFETIME).await;
        let _ = tokio::task::spawn_blocking(move || take(&mut locked(&state.import), id)).await;
    });
    Ok(preview)
}

async fn commit(
    State(state): State<Shared>,
    import_id: PathParam<Uuid>,
    request: JsonBody<Confirmation>,
) -> Result<StatusCode, ApiError> {
    let import_id = path(import_id)?;
    confirmed(request)?;
    blocking(move || {
        let mut import = locked(&state.import);
        if state.has_active_run() {
            return Err(ApiError::host_busy());
        }
        let preview = take(&mut import, import_id).ok_or_else(|| {
            ApiError::conflict(
                "import_stale",
                "La importación ha caducado o ya no está disponible.",
            )
        })?;
        let lock = state.root.lock_exclusive().map_err(ApiError::internal)?;
        portable::commit_import(&lock, &state.root, preview.staged)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

fn take(import: &mut Option<Preview>, id: Uuid) -> Option<Preview> {
    import.take_if(|preview| preview.id == id)
}
