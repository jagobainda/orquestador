use std::path::Path;
use std::sync::Arc;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use orq_core::interaction::Answer;
use orq_core::projection::{FramePayload, Run, RunState};
use orq_engine::providers::REGISTRY;
use orq_engine::supervisor::process::SystemCommands;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::projects::local_directory;
use super::providers::orchestrator_models;
use super::session::{self, ActiveRun};
use super::{Confirmation, JsonBody, PathParam, Shared, blocking, body, confirmed, locked, path};
use crate::error::ApiError;
use crate::host::{HostStart, UserMessage};
use crate::viewer::{self, Timeline, ViewerHandle, ViewerStart};

const DEFAULT_PAGE: u32 = 200;
const MAX_PAGE: u32 = 500;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartRun {
    project_id: Uuid,
    prompt: String,
    model: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendMessage {
    message_id: Uuid,
    text: String,
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    after: u64,
    #[serde(default = "default_page")]
    limit: u32,
}

struct OpenedRun {
    run: Run,
    active: Arc<ActiveRun>,
    request: HostStart,
    viewer: ViewerHandle,
}

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/active-runs", get(active_runs))
        .route("/runs", post(start))
        .route("/runs/{run_id}", get(snapshot))
        .route("/runs/{run_id}/events", get(events))
        .route("/runs/{run_id}/messages", post(message))
        .route("/runs/{run_id}/stop", post(stop))
        .route("/runs/{run_id}/pause", post(pause))
        .route("/runs/{run_id}/resume", post(resume))
        .route(
            "/runs/{run_id}/interactions/{interaction_id}/answer",
            post(answer),
        )
}

async fn active_runs(State(state): State<Shared>) -> Json<Value> {
    let summaries: Vec<_> = state
        .active_runs()
        .iter()
        .map(|active| active.summary())
        .collect();
    Json(json!({"activeRuns": summaries}))
}

async fn start(
    State(state): State<Shared>,
    request: JsonBody<StartRun>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let mut start = body(request)?;
    start.prompt = nonblank(start.prompt)?;
    let (created, run) = oneshot::channel();
    {
        let mut drivers = locked(&state.drivers);
        while drivers.try_join_next().is_some() {}
        drivers.spawn(launch(Arc::clone(&state), start, created));
    }
    let run = run.await.map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(json!({"run": run}))))
}

async fn launch(state: Shared, start: StartRun, created: oneshot::Sender<Result<Run, ApiError>>) {
    let shared = Arc::clone(&state);
    match blocking(move || open(&shared, start)).await {
        Ok(opened) => {
            let _ = created.send(Ok(opened.run));
            session::drive(state, opened.active, opened.request, opened.viewer).await;
        }
        Err(error) => {
            let _ = created.send(Err(error));
        }
    }
}

fn open(state: &Shared, start: StartRun) -> Result<OpenedRun, ApiError> {
    let StartRun {
        project_id,
        prompt,
        model,
    } = start;
    let _import = locked(&state.import);
    if !orchestrator_models(state)?
        .iter()
        .any(|enabled| enabled.id == model)
    {
        return Err(ApiError::invalid_model(&model));
    }
    let project = state
        .store()
        .project(project_id)?
        .ok_or_else(ApiError::not_found)?;
    let cwd = local_directory(Path::new(&project.path))?;
    let mut active_runs = locked(&state.active);
    if active_runs
        .iter()
        .any(|active| active.project_id == project_id)
    {
        return Err(ApiError::project_busy());
    }
    let FramePayload::RunUpdated(run) = state.store().create_run(project_id)?.payload else {
        return Err(ApiError::internal(
            "la ejecución creada no devolvió su estado",
        ));
    };
    let timeline = Timeline::new(run.id, Arc::clone(&state.store));
    let run_dir = state.root.run_dir(run.id);
    let viewer = viewer::start(ViewerStart {
        timeline: timeline.clone(),
        run_dir: run_dir.clone(),
        registry: REGISTRY,
        io: SystemCommands::provider_io(),
    })
    .or_else(|error| {
        state.store().transition(run.id, RunState::Failed)?;
        Err(error)
    })?;
    let active = Arc::new(ActiveRun::new(&run, timeline));
    active_runs.push(Arc::clone(&active));
    let request = HostStart {
        run_id: run.id,
        cwd,
        run_dir,
        data_dir: state.root.path().to_path_buf(),
        prompt,
        model,
    };
    Ok(OpenedRun {
        run,
        active,
        request,
        viewer,
    })
}

async fn snapshot(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let run_id = path(run_id)?;
    blocking(move || {
        let active = state.active_run(run_id);
        let store = state.store();
        let snapshot = store.snapshot(run_id)?.ok_or_else(ApiError::not_found)?;
        let interactions = active.map(|active| active.pending()).unwrap_or_default();
        Ok(Json(json!({
            "run": snapshot.run,
            "workers": snapshot.workers,
            "interactions": interactions,
            "cursor": snapshot.cursor,
        })))
    })
    .await
}

async fn events(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
    query: Result<Query<EventsQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let run_id = path(run_id)?;
    let Query(EventsQuery { after, limit }) = query.map_err(ApiError::rejected)?;
    if !(1..=MAX_PAGE).contains(&limit) {
        return Err(ApiError::invalid_request(
            "El tamaño de página debe estar entre 1 y 500.",
        ));
    }
    blocking(move || {
        let store = state.store();
        store.snapshot(run_id)?.ok_or_else(ApiError::not_found)?;
        let page = store.events_after(run_id, after, limit)?;
        Ok(Json(json!({
            "events": page.events,
            "next": page.next,
            "hasMore": page.has_more,
        })))
    })
    .await
}

async fn message(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
    request: JsonBody<SendMessage>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let run_id = path(run_id)?;
    let SendMessage { message_id, text } = body(request)?;
    let message = UserMessage {
        id: message_id,
        text: nonblank(text)?,
    };
    let session = live_run(&state, run_id).await?.session()?;
    let receipt = session.send_user_message(message).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"messageId": receipt.message_id})),
    ))
}

async fn stop(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
    request: JsonBody<Confirmation>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let run_id = path(run_id)?;
    confirmed(request)?;
    let active = live_run(&state, run_id).await?;
    session::request_stop(&active).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"state": RunState::Stopping})),
    ))
}

async fn pause(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let active = live_run(&state, path(run_id)?).await?;
    let paused = session::request_pause(active).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"state": paused}))))
}

async fn resume(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let active = live_run(&state, path(run_id)?).await?;
    let resumed = session::request_resume(active).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"state": resumed}))))
}

async fn answer(
    State(state): State<Shared>,
    ids: PathParam<(Uuid, Uuid)>,
    request: JsonBody<Answer>,
) -> Result<StatusCode, ApiError> {
    let (run_id, interaction_id) = path(ids)?;
    let answer = body(request)?;
    let session = live_run(&state, run_id).await?.session()?;
    session.answer(interaction_id, answer).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn live_run(state: &Shared, run_id: Uuid) -> Result<Arc<ActiveRun>, ApiError> {
    if let Some(active) = state.active_run(run_id) {
        return Ok(active);
    }
    let state = Arc::clone(state);
    blocking(move || {
        state
            .store()
            .snapshot(run_id)?
            .ok_or_else(ApiError::not_found)?;
        Err(ApiError::run_inactive())
    })
    .await
}

fn nonblank(text: String) -> Result<String, ApiError> {
    if text.trim().is_empty() {
        Err(ApiError::invalid_request("El mensaje está vacío."))
    } else {
        Ok(text)
    }
}

fn default_page() -> u32 {
    DEFAULT_PAGE
}
