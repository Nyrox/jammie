use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use jammie_api::*;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{no_content, rd, wr};
use crate::auth::AuthDevice;
use crate::error::{ApiResult, Res};
use crate::state::AppState;
use crate::sync;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(status))
        .routes(routes!(changes))
        .routes(routes!(push))
        .routes(routes!(get_pins, put_pins))
        .routes(routes!(sessions))
        .routes(routes!(put_my_session))
        .routes(routes!(session))
        .routes(routes!(command))
}

#[utoipa::path(get, path = "/sync/status", tag = "sync", responses((status = 200, body = SyncStatus)))]
async fn status(State(s): State<AppState>, dev: AuthDevice) -> ApiResult<SyncStatus> {
    let cursor = rd(&s, sync::current_cursor).await?;
    let device = crate::auth::load_device(&s, &dev.id, &dev.id).await?;
    Ok(Json(SyncStatus { cursor, device, server_time: jammie_core::time::now_ms() }))
}

/// Entity snapshots changed after `since` (0 = everything). One entry per entity, in commit order.
#[utoipa::path(get, path = "/sync/changes", tag = "sync", params(ChangesQuery), responses((status = 200, body = ChangesResponse)))]
async fn changes(State(s): State<AppState>, dev: AuthDevice, Query(q): Query<ChangesQuery>) -> ApiResult<ChangesResponse> {
    if let Some(since) = q.since.filter(|v| *v > 0) {
        let id = dev.id.clone();
        let _ = wr(&s, move |tx| sync::ack_cursor(tx, &id, since)).await;
    }
    Ok(Json(rd(&s, move |c| sync::changes(c, &q)).await?))
}

/// Replay mutations recorded on the device (possibly offline). Idempotent per `op_id`.
#[utoipa::path(post, path = "/sync/push", tag = "sync", request_body = PushRequest, responses((status = 200, body = PushResponse)))]
async fn push(State(s): State<AppState>, dev: AuthDevice, Json(req): Json<PushRequest>) -> ApiResult<PushResponse> {
    Ok(Json(sync::push(&s, &dev.id, req).await?))
}

#[utoipa::path(get, path = "/sync/pins", tag = "sync", responses((status = 200, body = PinsResponse)))]
async fn get_pins(State(s): State<AppState>, dev: AuthDevice) -> ApiResult<PinsResponse> {
    Ok(Json(sync::pins(&s, &dev.id).await?))
}

/// Replace this device's offline pins.
#[utoipa::path(put, path = "/sync/pins", tag = "sync", request_body = SetPins, responses((status = 200, body = PinsResponse)))]
async fn put_pins(State(s): State<AppState>, dev: AuthDevice, Json(req): Json<SetPins>) -> ApiResult<PinsResponse> {
    let id = dev.id.clone();
    wr(&s, move |tx| sync::set_pins(tx, &id, &req.pins)).await?;
    Ok(Json(sync::pins(&s, &dev.id).await?))
}

#[utoipa::path(get, path = "/sessions", tag = "sync", responses((status = 200, body = Vec<SessionInfo>)))]
async fn sessions(State(s): State<AppState>, _d: AuthDevice) -> ApiResult<Vec<SessionInfo>> {
    Ok(Json(s.sessions.list(&s).await?))
}

#[utoipa::path(get, path = "/sessions/{device_id}", tag = "sync", responses((status = 200, body = SessionInfo)))]
async fn session(State(s): State<AppState>, _d: AuthDevice, Path(device_id): Path<String>) -> ApiResult<SessionInfo> {
    Ok(Json(s.sessions.info(&s, &device_id).await?))
}

/// HTTP alternative to the websocket `state` message.
#[utoipa::path(put, path = "/sessions/me", tag = "sync", request_body = PlaybackState, responses((status = 204)))]
async fn put_my_session(State(s): State<AppState>, dev: AuthDevice, Json(state): Json<PlaybackState>) -> Res<StatusCode> {
    s.sessions.update(&s, &dev.id, state).await?;
    Ok(no_content())
}

/// Send a remote-control command to another (online) device.
#[utoipa::path(post, path = "/sessions/{device_id}/command", tag = "sync", request_body = CommandRequest, responses((status = 204), (status = 409, description = "device offline")))]
async fn command(State(s): State<AppState>, dev: AuthDevice, Path(device_id): Path<String>, Json(req): Json<CommandRequest>) -> Res<StatusCode> {
    if !s.sessions.is_online(&device_id) {
        return Err(jammie_core::Error::Conflict("that device is offline".into()).into());
    }
    s.events.to_device(&device_id, ServerMessage::Command { from_device_id: dev.id, command: req.command });
    Ok(no_content())
}
