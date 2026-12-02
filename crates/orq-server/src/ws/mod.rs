use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use axum::routing::get;
use orq_core::projection::RunEventFrame;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, interval_at};
use uuid::Uuid;

use crate::api::{PathParam, Shared, blocking, path};
use crate::error::ApiError;

const REPLAY_PAGE: u32 = 500;
const PING_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    after: u64,
}

pub(crate) fn routes() -> Router<Shared> {
    Router::new().route("/runs/{run_id}/ws", get(upgrade))
}

async fn upgrade(
    State(state): State<Shared>,
    run_id: PathParam<Uuid>,
    cursor: Result<Query<Cursor>, QueryRejection>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let run_id = path(run_id)?;
    let Query(Cursor { after }) = cursor.map_err(ApiError::rejected)?;
    let upgrade = upgrade.map_err(ApiError::rejected)?;
    let shared = Arc::clone(&state);
    let watermark = blocking(move || {
        let snapshot = shared.store().snapshot(run_id)?;
        Ok(snapshot.ok_or_else(ApiError::not_found)?.cursor)
    })
    .await?;
    if after > watermark {
        return Err(ApiError::invalid_request(
            "El cursor no pertenece a esta ejecución.",
        ));
    }
    Ok(upgrade.on_upgrade(move |socket| stream(socket, state, run_id, after)))
}

async fn stream(mut socket: WebSocket, state: Shared, run_id: Uuid, after: u64) {
    let live = state.active_run(run_id).map(|active| active.subscribe());
    let mut last = after;
    loop {
        let shared = Arc::clone(&state);
        let Ok(page) =
            blocking(move || Ok(shared.store().events_after(run_id, last, REPLAY_PAGE)?)).await
        else {
            return;
        };
        for frame in &page.events {
            if !send(&mut socket, frame, &mut last).await {
                return;
            }
        }
        if !page.has_more {
            break;
        }
    }
    if let Some(mut live) = live {
        let mut ping = interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
        loop {
            let open = tokio::select! {
                frame = live.recv() => match frame {
                    Ok(frame) if frame.seq > last => send(&mut socket, &frame, &mut last).await,
                    Ok(_) => true,
                    Err(RecvError::Lagged(_) | RecvError::Closed) => false,
                },
                message = socket.recv() => !matches!(message, None | Some(Err(_) | Ok(Message::Close(_)))),
                _ = ping.tick() => socket.send(Message::Ping(Default::default())).await.is_ok(),
            };
            if !open {
                break;
            }
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}

async fn send(socket: &mut WebSocket, frame: &RunEventFrame, last: &mut u64) -> bool {
    let Ok(text) = serde_json::to_string(frame) else {
        return false;
    };
    *last = frame.seq;
    socket.send(Message::Text(text.into())).await.is_ok()
}
