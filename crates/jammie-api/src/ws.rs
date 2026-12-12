use crate::common::*;
use crate::jobs::Job;
use crate::playback::{PlaybackState, RemoteCommand, SessionInfo};

dto! {
    /// Messages pushed by the server over `GET /api/v1/ws`.
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum ServerMessage {
        Hello { device_id: Id, server_version: String, cursor: i64 },
        /// Library/sync data changed; pull `/sync/changes?since=…` or refetch views.
        Changed { cursor: i64, entities: Vec<String> },
        Job { job: Job },
        Session { session: SessionInfo },
        SessionEnded { device_id: Id },
        /// Remote-control command addressed to this device.
        Command { from_device_id: Id, command: RemoteCommand },
        Notification { level: String, message: String },
        Pong,
    }

    /// Messages a client sends over the websocket.
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum ClientMessage {
        Ping,
        /// Report this device's playback state (throttle to ≤ 1/s; send on every change).
        State { state: PlaybackState },
        /// Playback stopped / device going idle.
        Idle,
        Command { target_device_id: Id, command: RemoteCommand },
    }
}
