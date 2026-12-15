//! Live playback sessions per device (now playing, queue) and remote-control routing.

use std::sync::Arc;

use dashmap::{DashMap, DashSet};
use jammie_api::{PlaybackState, ServerMessage, SessionInfo};
use jammie_core::{Result, time};
use rusqlite::params;

use crate::events::Events;
use crate::state::AppState;

#[derive(Debug, Clone)]
struct Online {
    connections: usize,
    name: String,
    platform: String,
}

#[derive(Clone)]
pub struct Sessions {
    online: Arc<DashMap<String, Online>>,
    states: Arc<DashMap<String, PlaybackState>>,
    last_persist: Arc<DashMap<String, i64>>,
    revoked: Arc<DashSet<String>>,
    events: Events,
}

impl Sessions {
    pub fn new(events: Events) -> Self {
        Self {
            online: Arc::new(DashMap::new()),
            states: Arc::new(DashMap::new()),
            last_persist: Arc::new(DashMap::new()),
            revoked: Arc::new(DashSet::new()),
            events,
        }
    }

    pub fn connect(&self, id: &str, name: &str, platform: &str) {
        self.revoked.remove(id);
        self.online
            .entry(id.to_string())
            .and_modify(|o| o.connections += 1)
            .or_insert(Online { connections: 1, name: name.to_string(), platform: platform.to_string() });
    }

    /// One websocket of a device closed. Returns true if the device went offline.
    pub fn disconnect_one(&self, id: &str) -> bool {
        let mut gone = false;
        if let Some(mut o) = self.online.get_mut(id) {
            o.connections = o.connections.saturating_sub(1);
            gone = o.connections == 0;
        }
        if gone {
            self.online.remove(id);
            self.events.broadcast(ServerMessage::SessionEnded { device_id: id.to_string() });
        }
        gone
    }

    /// Force-disconnect (device revoked).
    pub fn disconnect(&self, id: &str) {
        self.revoked.insert(id.to_string());
        self.online.remove(id);
        self.states.remove(id);
        self.events.broadcast(ServerMessage::SessionEnded { device_id: id.to_string() });
    }

    pub fn is_revoked(&self, id: &str) -> bool {
        self.revoked.contains(id)
    }

    pub fn is_online(&self, id: &str) -> bool {
        self.online.contains_key(id)
    }

    pub fn online_ids(&self) -> Vec<String> {
        self.online.iter().map(|e| e.key().clone()).collect()
    }

    pub fn state_of(&self, id: &str) -> Option<PlaybackState> {
        self.states.get(id).map(|s| s.clone())
    }

    /// Store a device's state, persist (throttled) and notify other devices.
    pub async fn update(&self, app: &AppState, device_id: &str, mut ps: PlaybackState) -> Result<()> {
        ps.updated_at = time::now_ms();
        let prev_track = self.states.get(device_id).and_then(|s| current_track(&s));
        let prev_library_track = self.states.get(device_id).and_then(|s| current_library_track(&s));
        self.states.insert(device_id.to_string(), ps.clone());
        let now = time::now_ms();
        let due = self.last_persist.get(device_id).map(|t| now - *t > 10_000).unwrap_or(true);
        if due || prev_track != current_track(&ps) {
            self.last_persist.insert(device_id.to_string(), now);
            persist(app, device_id, &ps).await?;
        }
        // Last.fm "now playing" when a library track starts (scrobbles come from play reports).
        if ps.playing
            && let Some(t) = current_library_track(&ps)
            && prev_library_track.as_deref() != Some(t.as_str())
        {
            crate::lastfm::now_playing(app, &t).await;
        }
        crate::discord::on_state(app, &ps);
        let info = self.info(app, device_id).await?;
        self.events.broadcast_except(device_id, ServerMessage::Session { session: info });
        Ok(())
    }

    pub async fn persist_now(&self, app: &AppState, device_id: &str) {
        if let Some(ps) = self.state_of(device_id) {
            let _ = persist(app, device_id, &ps).await;
        }
    }

    /// Build the public view of a device's session (falls back to the last persisted state).
    pub async fn info(&self, app: &AppState, device_id: &str) -> Result<SessionInfo> {
        let id = device_id.to_string();
        let mem = self.state_of(device_id);
        let online = self.is_online(device_id);
        let (name, platform, persisted): (String, String, Option<String>) = app
            .db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT d.name, d.platform, p.state FROM devices d LEFT JOIN playback_sessions p ON p.device_id = d.id WHERE d.id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .await?;
        let state = mem.or_else(|| persisted.and_then(|s| serde_json::from_str(&s).ok()));
        let (track_id, remote) = state
            .as_ref()
            .and_then(|s| s.queue.get(s.index.max(0) as usize))
            .map(|e| (e.track_id.clone(), e.remote.clone()))
            .unwrap_or((None, None));
        let now_playing = match track_id {
            Some(t) => app
                .db
                .read(move |c| crate::library::summary::track_summaries(c, &[t]))
                .await?
                .into_iter()
                .next(),
            None => None,
        };
        Ok(SessionInfo {
            device_id: device_id.to_string(),
            device_name: name,
            platform,
            online,
            state,
            now_playing,
            now_playing_remote: remote,
        })
    }

    pub async fn list(&self, app: &AppState) -> Result<Vec<SessionInfo>> {
        let ids: Vec<String> = app
            .db
            .read(|c| {
                let mut st = c.prepare(
                    "SELECT d.id FROM devices d LEFT JOIN playback_sessions p ON p.device_id = d.id
                     WHERE d.revoked_at IS NULL ORDER BY COALESCE(p.updated_at, d.last_seen_at, 0) DESC",
                )?;
                Ok(st.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?)
            })
            .await?;
        let mut out = Vec::new();
        for id in ids {
            let info = self.info(app, &id).await?;
            if info.online || info.state.is_some() {
                out.push(info);
            }
        }
        Ok(out)
    }
}

fn current_library_track(s: &PlaybackState) -> Option<String> {
    s.queue.get(s.index.max(0) as usize).and_then(|e| e.track_id.clone())
}

fn current_track(s: &PlaybackState) -> Option<String> {
    s.queue.get(s.index.max(0) as usize).map(|e| e.uid.clone())
}

async fn persist(app: &AppState, device_id: &str, ps: &PlaybackState) -> Result<()> {
    let (id, json) = (device_id.to_string(), serde_json::to_string(ps)?);
    app.db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO playback_sessions (device_id, state, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(device_id) DO UPDATE SET state = excluded.state, updated_at = excluded.updated_at",
                params![id, json, time::now_ms()],
            )?;
            Ok(())
        })
        .await
}
