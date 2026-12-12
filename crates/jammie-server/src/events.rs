//! In-process event bus feeding websocket clients.

use std::sync::Arc;
use std::time::Duration;

use jammie_api::ServerMessage;
use jammie_core::db::Db;
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub struct Envelope {
    /// `None` = broadcast to every connected device; `Some(id)` = only that device.
    pub target: Option<String>,
    /// Device that caused the event (not echoed back to it when `skip_origin`).
    pub origin: Option<String>,
    pub msg: ServerMessage,
}

#[derive(Clone)]
pub struct Events {
    tx: broadcast::Sender<Arc<Envelope>>,
}

impl Default for Events {
    fn default() -> Self {
        Self::new()
    }
}

impl Events {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Envelope>> {
        self.tx.subscribe()
    }

    pub fn broadcast(&self, msg: ServerMessage) {
        let _ = self.tx.send(Arc::new(Envelope { target: None, origin: None, msg }));
    }

    pub fn broadcast_except(&self, origin: &str, msg: ServerMessage) {
        let _ = self.tx.send(Arc::new(Envelope { target: None, origin: Some(origin.to_string()), msg }));
    }

    pub fn to_device(&self, device_id: &str, msg: ServerMessage) {
        let _ = self.tx.send(Arc::new(Envelope { target: Some(device_id.to_string()), origin: None, msg }));
    }

    pub fn notify(&self, level: &str, message: impl Into<String>) {
        self.broadcast(ServerMessage::Notification { level: level.into(), message: message.into() });
    }

    /// Watch the change log and broadcast `changed` (coalesced, at most every 500 ms).
    pub fn spawn_change_watcher(&self, db: Db) {
        let events = self.clone();
        tokio::spawn(async move {
            let mut last: i64 = db
                .read(|c| Ok(c.query_row("SELECT COALESCE(MAX(seq), 0) FROM change_log", [], |r| r.get(0))?))
                .await
                .unwrap_or(0);
            let mut tick = tokio::time::interval(Duration::from_millis(500));
            loop {
                tick.tick().await;
                let since = last;
                let res = db
                    .read(move |c| {
                        let max: i64 = c.query_row("SELECT COALESCE(MAX(seq), 0) FROM change_log", [], |r| r.get(0))?;
                        if max <= since {
                            return Ok((max, vec![]));
                        }
                        let mut st = c.prepare("SELECT DISTINCT entity FROM change_log WHERE seq > ?1")?;
                        let kinds = st.query_map([since], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                        Ok((max, kinds))
                    })
                    .await;
                if let Ok((max, kinds)) = res {
                    if max > last {
                        last = max;
                        events.broadcast(ServerMessage::Changed { cursor: max, entities: kinds });
                    }
                }
            }
        });
    }
}
