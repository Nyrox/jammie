//! Shared application state.

use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use jammie_core::cache::ProviderCache;
use jammie_core::config::Config;
use jammie_core::db::Db;
use jammie_media::MediaTools;

use crate::auth::AuthDevice;
use crate::diskcache::DiskCache;
use crate::events::Events;
use crate::jobs::JobQueue;
use crate::integrations::IntegrationsHandle;
use crate::settings::SettingsStore;
use crate::storage::Storage;
use crate::sync::sessions::Sessions;

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub cfg: Config,
    pub db: Db,
    pub storage: Storage,
    pub cache: DiskCache,
    pub media: MediaTools,
    pub events: Events,
    pub jobs: JobQueue,
    pub settings: SettingsStore,
    pub provider_cache: ProviderCache,
    /// General-purpose HTTP client (Jellyfin, artwork proxy, …).
    pub http: reqwest::Client,
    pub auth_cache: moka::sync::Cache<String, AuthDevice>,
    pub last_seen: DashMap<String, i64>,
    pub sessions: Sessions,
    pub integrations: IntegrationsHandle,
    /// MilkDrop presets for the web visualizer.
    pub visualizer: crate::visualizer::Presets,
    /// Versions of external tools (refreshed after a yt-dlp self-update).
    pub tools: arc_swap::ArcSwap<ToolInfo>,
    pub started_at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct ToolInfo {
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
    pub ytdlp: Option<String>,
}

impl Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub fn new(inner: Inner) -> Self {
        AppState(Arc::new(inner))
    }
}

pub fn auth_cache() -> moka::sync::Cache<String, AuthDevice> {
    moka::sync::Cache::builder().max_capacity(10_000).time_to_live(Duration::from_secs(60)).build()
}
