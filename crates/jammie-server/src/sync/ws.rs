//! Websocket: live events (changes, jobs, notifications), playback-session state and
//! remote-control routing between devices.

use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures::{SinkExt, StreamExt};
use jammie_api::{ClientMessage, ServerMessage};
use tokio::sync::broadcast::error::RecvError;

use crate::auth::AuthDevice;
use crate::state::AppState;

pub async fn handler(State(s): State<AppState>, dev: AuthDevice, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(4 * 1024 * 1024).on_upgrade(move |socket| run(s, dev, socket))
}

fn encode(msg: &ServerMessage) -> Option<Message> {
    serde_json::to_string(msg).ok().map(|t| Message::Text(t.into()))
}

async fn run(s: AppState, dev: AuthDevice, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    let mut events = s.events.subscribe();
    s.sessions.connect(&dev.id, &dev.name, &dev.platform);
    tracing::debug!(device = %dev.id, "websocket connected");

    let cursor = s.db.read(crate::sync::current_cursor).await.unwrap_or(0);
    let hello = ServerMessage::Hello { device_id: dev.id.clone(), server_version: env!("CARGO_PKG_VERSION").to_string(), cursor };
    if let Some(m) = encode(&hello) {
        if tx.send(m).await.is_err() {
            s.sessions.disconnect_one(&dev.id);
            return;
        }
    }
    // Current sessions of other devices so the client can show "playing on …" right away.
    if let Ok(list) = s.sessions.list(&s).await {
        for session in list.into_iter().filter(|x| x.device_id != dev.id) {
            if let Some(m) = encode(&ServerMessage::Session { session }) {
                let _ = tx.send(m).await;
            }
        }
    }

    let mut keepalive = tokio::time::interval(Duration::from_secs(25));
    keepalive.tick().await;
    let mut last_rx = std::time::Instant::now();
    loop {
        tokio::select! {
            incoming = rx.next() => {
                let Some(Ok(msg)) = incoming else { break };
                last_rx = std::time::Instant::now();
                match msg {
                    Message::Text(text) => {
                        let reply = handle_client(&s, &dev, text.as_str()).await;
                        if let Some(r) = reply.as_ref().and_then(encode) {
                            if tx.send(r).await.is_err() {
                                break;
                            }
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            ev = events.recv() => {
                match ev {
                    Ok(env) => {
                        if env.target.as_deref().is_some_and(|t| t != dev.id) {
                            continue;
                        }
                        if env.origin.as_deref() == Some(dev.id.as_str()) {
                            continue;
                        }
                        if let Some(m) = encode(&env.msg) {
                            if tx.send(m).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(RecvError::Lagged(n)) => {
                        // Missed events: tell the client to resync instead of replaying them.
                        tracing::debug!(device = %dev.id, missed = n, "websocket lagged");
                        let cursor = s.db.read(crate::sync::current_cursor).await.unwrap_or(0);
                        let msg = ServerMessage::Changed { cursor, entities: crate::sync::ENTITIES.iter().map(|e| e.to_string()).collect() };
                        if let Some(m) = encode(&msg) {
                            if tx.send(m).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            _ = keepalive.tick() => {
                if s.sessions.is_revoked(&dev.id) {
                    let _ = tx.send(Message::Close(None)).await;
                    break;
                }
                if last_rx.elapsed() > Duration::from_secs(90) {
                    break; // dead peer
                }
                if tx.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
        }
    }
    s.sessions.persist_now(&s, &dev.id).await;
    s.sessions.disconnect_one(&dev.id);
    tracing::debug!(device = %dev.id, "websocket closed");
}

async fn handle_client(s: &AppState, dev: &AuthDevice, text: &str) -> Option<ServerMessage> {
    let msg: ClientMessage = match serde_json::from_str(text) {
        Ok(m) => m,
        Err(e) => {
            return Some(ServerMessage::Notification { level: "warning".into(), message: format!("unrecognised message: {e}") });
        }
    };
    match msg {
        ClientMessage::Ping => Some(ServerMessage::Pong),
        ClientMessage::State { state } => {
            let track = state.queue.get(state.index.max(0) as usize).and_then(|e| e.track_id.clone());
            let playing = state.playing;
            let prev = s.sessions.state_of(&dev.id).and_then(|p| p.queue.get(p.index.max(0) as usize).and_then(|e| e.track_id.clone()));
            if let Err(e) = s.sessions.update(s, &dev.id, state).await {
                tracing::warn!(error = %e, "session update failed");
            }
            if playing
                && let Some(t) = track
                && prev.as_deref() != Some(t.as_str())
            {
                crate::lastfm::now_playing(s, &t).await;
            }
            None
        }
        ClientMessage::Idle => {
            if let Some(mut st) = s.sessions.state_of(&dev.id) {
                st.playing = false;
                if let Err(e) = s.sessions.update(s, &dev.id, st).await {
                    tracing::warn!(error = %e, "session update failed");
                }
            }
            None
        }
        ClientMessage::Command { target_device_id, command } => {
            if !s.sessions.is_online(&target_device_id) {
                return Some(ServerMessage::Notification { level: "warning".into(), message: "That device is offline".into() });
            }
            s.events.to_device(&target_device_id, ServerMessage::Command { from_device_id: dev.id.clone(), command });
            None
        }
    }
}
