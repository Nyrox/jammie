//! Runtime settings persisted in SQLite. Secrets are write-only through the API.
//!
//! Secrets can also be seeded from the environment (`JAMMIE_SPOTIFY_CLIENT_SECRET`, …) so a
//! Kubernetes Secret can provide them; DB values set through the UI win.
//!
//! OAuth grants (access + refresh tokens of connected Spotify / SoundCloud accounts) are secrets
//! too: JSON [`Grant`]s that only the server reads. The API exposes the account name and expiry.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use jammie_api::*;
use jammie_core::Result;
use jammie_core::db::Db;
use jammie_core::db::util::{get_setting, set_setting};
use parking_lot_like::RwLock;
use serde::{Deserialize, Serialize};

use crate::oauth::{Grant, Service};

/// Tiny wrapper so we don't need another dependency.
mod parking_lot_like {
    pub struct RwLock<T>(std::sync::RwLock<T>);
    impl<T> RwLock<T> {
        pub fn new(v: T) -> Self {
            Self(std::sync::RwLock::new(v))
        }
        pub fn read(&self) -> std::sync::RwLockReadGuard<'_, T> {
            self.0.read().unwrap_or_else(|e| e.into_inner())
        }
        pub fn write(&self) -> std::sync::RwLockWriteGuard<'_, T> {
            self.0.write().unwrap_or_else(|e| e.into_inner())
        }
    }
}

/// Secret names.
pub mod secret {
    pub const SPOTIFY_CLIENT_SECRET: &str = "spotify_client_secret";
    /// JSON `oauth::Grant` of the connected Spotify account.
    pub const SPOTIFY_GRANT: &str = "spotify_oauth_grant";
    pub const SOUNDCLOUD_CLIENT_SECRET: &str = "soundcloud_client_secret";
    /// Manually copied OAuth token (advanced; unused while an account is connected).
    pub const SOUNDCLOUD_OAUTH: &str = "soundcloud_oauth_token";
    /// JSON `oauth::Grant` of the connected SoundCloud account.
    pub const SOUNDCLOUD_GRANT: &str = "soundcloud_oauth_grant";
    pub const BANDCAMP_COOKIE: &str = "bandcamp_identity_cookie";
    pub const YOUTUBE_COOKIES: &str = "youtube_cookies";
    pub const LASTFM_SECRET: &str = "lastfm_api_secret";
    pub const LASTFM_SESSION: &str = "lastfm_session_key";
    pub const ACOUSTID_KEY: &str = "acoustid_api_key";
    pub const DISCOGS_TOKEN: &str = "discogs_token";
    pub const RYM_COOKIE: &str = "rym_cookie";
    pub const SERVER_SECRET: &str = "server_secret";
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PublicIntegrationSettings {
    pub spotify_client_id: Option<String>,
    pub soundcloud_client_id: Option<String>,
    pub bandcamp_fan_username: Option<String>,
    pub lastfm_api_key: Option<String>,
    pub lastfm_username: Option<String>,
    pub lastfm_scrobble: bool,
    pub lastfm_sync_loved: bool,
    pub rym_enabled: bool,
    pub rym_min_interval_secs: i32,
}

impl Default for PublicIntegrationSettings {
    fn default() -> Self {
        Self {
            spotify_client_id: None,
            soundcloud_client_id: None,
            bandcamp_fan_username: None,
            lastfm_api_key: None,
            lastfm_username: None,
            lastfm_scrobble: true,
            lastfm_sync_loved: true,
            rym_enabled: false,
            rym_min_interval_secs: 15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Stored {
    pub library: LibrarySettings,
    pub playback: PlaybackSettings,
    pub radio_defaults: RadioWeights,
    pub integrations: PublicIntegrationSettings,
}

pub fn default_library() -> LibrarySettings {
    LibrarySettings {
        online_metadata: true,
        auto_identify: true,
        auto_apply_threshold: 0.80,
        source_priority: vec![RemoteProvider::Bandcamp, RemoteProvider::Soundcloud, RemoteProvider::Youtube],
        download_format: "best".into(),
        fetch_artist_images: true,
        discography_refresh_days: 14,
        discography_find_sources: true,
    }
}

pub fn default_playback() -> PlaybackSettings {
    PlaybackSettings { transcode_codec: "opus".into(), high_kbps: 192, medium_kbps: 128, low_kbps: 64 }
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            library: default_library(),
            playback: default_playback(),
            radio_defaults: crate::reco::preset_weights(RadioPreset::Balanced),
            integrations: PublicIntegrationSettings::default(),
        }
    }
}

#[derive(Clone)]
pub struct SettingsStore {
    db: Db,
    stored: Arc<RwLock<Stored>>,
    secrets: Arc<RwLock<BTreeMap<String, String>>>,
    version: Arc<AtomicU64>,
}

const KEY_SETTINGS: &str = "settings";
const KEY_SECRETS: &str = "secrets";

fn env_seed() -> Vec<(&'static str, &'static str)> {
    vec![
        ("JAMMIE_SPOTIFY_CLIENT_SECRET", secret::SPOTIFY_CLIENT_SECRET),
        ("JAMMIE_SOUNDCLOUD_CLIENT_SECRET", secret::SOUNDCLOUD_CLIENT_SECRET),
        ("JAMMIE_SOUNDCLOUD_OAUTH_TOKEN", secret::SOUNDCLOUD_OAUTH),
        ("JAMMIE_BANDCAMP_IDENTITY_COOKIE", secret::BANDCAMP_COOKIE),
        ("JAMMIE_LASTFM_API_SECRET", secret::LASTFM_SECRET),
        ("JAMMIE_ACOUSTID_API_KEY", secret::ACOUSTID_KEY),
        ("JAMMIE_DISCOGS_TOKEN", secret::DISCOGS_TOKEN),
        ("JAMMIE_RYM_COOKIE", secret::RYM_COOKIE),
    ]
}

impl SettingsStore {
    pub async fn load(db: Db) -> Result<SettingsStore> {
        let (mut stored, mut secrets) = db
            .read(|c| {
                let s: Option<Stored> = get_setting(c, KEY_SETTINGS)?;
                let sec: Option<BTreeMap<String, String>> = get_setting(c, KEY_SECRETS)?;
                Ok((s.unwrap_or_default(), sec.unwrap_or_default()))
            })
            .await?;
        let mut dirty = false;
        if !secrets.contains_key(secret::SERVER_SECRET) {
            secrets.insert(secret::SERVER_SECRET.into(), jammie_core::ids::random_token(32));
            dirty = true;
        }
        for (env, key) in env_seed() {
            if let Ok(v) = std::env::var(env) {
                if !v.trim().is_empty() && !secrets.contains_key(key) {
                    secrets.insert(key.to_string(), v.trim().to_string());
                    dirty = true;
                }
            }
        }
        let public_env = [
            ("JAMMIE_SPOTIFY_CLIENT_ID", &mut stored.integrations.spotify_client_id),
            ("JAMMIE_SOUNDCLOUD_CLIENT_ID", &mut stored.integrations.soundcloud_client_id),
            ("JAMMIE_LASTFM_API_KEY", &mut stored.integrations.lastfm_api_key),
        ];
        for (env, slot) in public_env {
            if slot.is_none() {
                if let Ok(v) = std::env::var(env) {
                    if !v.trim().is_empty() {
                        *slot = Some(v.trim().to_string());
                        dirty = true;
                    }
                }
            }
        }
        let store = SettingsStore {
            db,
            stored: Arc::new(RwLock::new(stored)),
            secrets: Arc::new(RwLock::new(secrets)),
            version: Arc::new(AtomicU64::new(1)),
        };
        if dirty {
            store.persist().await?;
        }
        Ok(store)
    }

    async fn persist(&self) -> Result<()> {
        self.persist_inner(true).await
    }

    /// Write settings and secrets; `bump` = provider clients must be rebuilt.
    async fn persist_inner(&self, bump: bool) -> Result<()> {
        let s = self.stored.read().clone();
        let sec = self.secrets.read().clone();
        self.db
            .write(move |tx| {
                set_setting(tx, KEY_SETTINGS, &s)?;
                set_setting(tx, KEY_SECRETS, &sec)?;
                Ok(())
            })
            .await?;
        if bump {
            self.version.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Increments whenever settings change (used to rebuild provider clients lazily).
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    pub fn get(&self) -> Stored {
        self.stored.read().clone()
    }

    pub fn secret(&self, name: &str) -> Option<String> {
        self.secrets.read().get(name).cloned().filter(|s| !s.is_empty())
    }

    pub fn has_secret(&self, name: &str) -> bool {
        self.secret(name).is_some()
    }

    pub async fn set_secret(&self, name: &str, value: Option<String>) -> Result<()> {
        {
            let mut s = self.secrets.write();
            match value.filter(|v| !v.trim().is_empty()) {
                Some(v) => s.insert(name.to_string(), v.trim().to_string()),
                None => s.remove(name),
            };
        }
        self.persist().await
    }

    /// The stored OAuth grant of a connected account.
    pub fn grant(&self, service: Service) -> Option<Grant> {
        let raw = self.secret(service.grant_secret()?)?;
        match serde_json::from_str(&raw) {
            Ok(g) => Some(g),
            Err(e) => {
                tracing::warn!(service = service.as_str(), error = %e, "unreadable OAuth grant ignored");
                None
            }
        }
    }

    /// Store (connect) or remove (disconnect) an account's grant. Rebuilds the provider clients.
    pub async fn set_grant(&self, service: Service, grant: Option<&Grant>) -> Result<()> {
        let Some(name) = service.grant_secret() else { return Ok(()) };
        let value = grant.map(serde_json::to_string).transpose()?;
        self.set_secret(name, value).await
    }

    /// Persist refreshed tokens, unless the account was disconnected or reconnected meanwhile
    /// (returns `false` then). Clients read tokens through `oauth::StoredToken` on every
    /// request, so this does not bump the version (no rebuild needed).
    pub async fn store_refreshed_grant(&self, service: Service, grant: &Grant) -> Result<bool> {
        let Some(name) = service.grant_secret() else { return Ok(false) };
        let value = serde_json::to_string(grant)?;
        {
            let mut sec = self.secrets.write();
            let same = sec.get(name).and_then(|raw| serde_json::from_str::<Grant>(raw).ok()).is_some_and(|cur| cur.connected_at == grant.connected_at);
            if !same {
                return Ok(false);
            }
            sec.insert(name.to_string(), value);
        }
        self.persist_inner(false).await?;
        Ok(true)
    }

    /// Disconnect, but only the connection made at `connected_at` (not a newer one).
    pub async fn remove_grant_if(&self, service: Service, connected_at: i64) -> Result<()> {
        if self.grant(service).is_some_and(|g| g.connected_at == connected_at) {
            self.set_grant(service, None).await?;
        }
        Ok(())
    }

    pub async fn update(&self, f: impl FnOnce(&mut Stored)) -> Result<()> {
        {
            let mut s = self.stored.write();
            f(&mut s);
        }
        self.persist().await
    }

    /// Apply an API patch.
    pub async fn apply_patch(&self, p: SettingsPatch) -> Result<()> {
        // Tokens belong to the app that issued them: a different client id orphans them.
        let mut drop_grants: Vec<&'static str> = vec![];
        {
            let mut s = self.stored.write();
            if let Some(l) = p.library {
                s.library = l;
            }
            if let Some(pb) = p.playback {
                s.playback = pb;
            }
            if let Some(w) = p.radio_defaults {
                s.radio_defaults = w;
            }
            let i = &mut s.integrations;
            let opt = |v: String| if v.trim().is_empty() { None } else { Some(v.trim().to_string()) };
            if let Some(v) = p.spotify_client_id {
                let v = opt(v);
                if v != i.spotify_client_id {
                    drop_grants.push(secret::SPOTIFY_GRANT);
                }
                i.spotify_client_id = v;
            }
            if let Some(v) = p.soundcloud_client_id {
                let v = opt(v);
                if v != i.soundcloud_client_id {
                    drop_grants.push(secret::SOUNDCLOUD_GRANT);
                }
                i.soundcloud_client_id = v;
            }
            if let Some(v) = p.lastfm_api_key {
                i.lastfm_api_key = opt(v);
            }
            if let Some(v) = p.lastfm_scrobble {
                i.lastfm_scrobble = v;
            }
            if let Some(v) = p.lastfm_sync_loved {
                i.lastfm_sync_loved = v;
            }
            if let Some(v) = p.rym_enabled {
                i.rym_enabled = v;
            }
            if let Some(v) = p.rym_min_interval_secs {
                i.rym_min_interval_secs = v.max(10);
            }
        }
        {
            let mut sec = self.secrets.write();
            let mut put = |name: &str, v: Option<String>| {
                if let Some(v) = v {
                    if v.trim().is_empty() {
                        sec.remove(name);
                    } else {
                        sec.insert(name.to_string(), v.trim().to_string());
                    }
                }
            };
            put(secret::SPOTIFY_CLIENT_SECRET, p.spotify_client_secret);
            put(secret::SOUNDCLOUD_CLIENT_SECRET, p.soundcloud_client_secret);
            put(secret::SOUNDCLOUD_OAUTH, p.soundcloud_oauth_token);
            put(secret::BANDCAMP_COOKIE, p.bandcamp_identity_cookie);
            put(secret::YOUTUBE_COOKIES, p.youtube_cookies);
            put(secret::LASTFM_SECRET, p.lastfm_api_secret);
            put(secret::ACOUSTID_KEY, p.acoustid_api_key);
            put(secret::DISCOGS_TOKEN, p.discogs_token);
            put(secret::RYM_COOKIE, p.rym_cookie);
            for name in drop_grants {
                sec.remove(name);
            }
        }
        self.persist().await
    }

    /// Public view of a connected account (never the tokens).
    pub fn account(&self, service: Service) -> Option<ConnectedAccount> {
        self.grant(service).map(|g| ConnectedAccount { name: g.account, connected_at: g.connected_at, expires_at: g.expires_at })
    }

    /// API view (secrets masked).
    pub fn to_api(&self) -> Settings {
        let s = self.get();
        let i = &s.integrations;
        Settings {
            library: s.library.clone(),
            playback: s.playback.clone(),
            radio_defaults: s.radio_defaults.clone(),
            integrations: Integrations {
                spotify: SpotifySettings {
                    client_id: i.spotify_client_id.clone(),
                    client_secret_set: self.has_secret(secret::SPOTIFY_CLIENT_SECRET),
                    account: self.account(Service::Spotify),
                },
                soundcloud: SoundcloudSettings {
                    client_id: i.soundcloud_client_id.clone(),
                    client_secret_set: self.has_secret(secret::SOUNDCLOUD_CLIENT_SECRET),
                    oauth_token_set: self.has_secret(secret::SOUNDCLOUD_OAUTH),
                    account: self.account(Service::Soundcloud),
                },
                bandcamp: BandcampSettings {
                    identity_cookie_set: self.has_secret(secret::BANDCAMP_COOKIE),
                    fan_username: i.bandcamp_fan_username.clone(),
                },
                youtube: YoutubeSettings { cookies_set: self.has_secret(secret::YOUTUBE_COOKIES) },
                lastfm: LastfmSettings {
                    api_key: i.lastfm_api_key.clone(),
                    api_secret_set: self.has_secret(secret::LASTFM_SECRET),
                    username: i.lastfm_username.clone().filter(|_| self.has_secret(secret::LASTFM_SESSION)),
                    scrobble: i.lastfm_scrobble,
                    sync_loved: i.lastfm_sync_loved,
                },
                acoustid: AcoustidSettings { api_key_set: self.has_secret(secret::ACOUSTID_KEY) },
                discogs: DiscogsSettings { token_set: self.has_secret(secret::DISCOGS_TOKEN) },
                rym: RymSettings {
                    enabled: i.rym_enabled,
                    cookie_set: self.has_secret(secret::RYM_COOKIE),
                    min_interval_secs: i.rym_min_interval_secs,
                },
            },
        }
    }
}
