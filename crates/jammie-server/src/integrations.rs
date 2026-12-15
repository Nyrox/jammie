//! External service clients built from settings. Rebuilt lazily whenever settings change, so
//! adding an API key in the UI takes effect immediately without a restart.
//!
//! OAuth access tokens are not baked into the clients: they read them through
//! [`crate::oauth::StoredToken`] on every request, so refreshed tokens apply immediately too.

use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwapOption;
use jammie_core::cache::ProviderCache;
use jammie_metadata::{AcoustId, CoverArtArchive, Deezer, Discogs, LastFm, MusicBrainz, Rym, Wikidata};

use crate::settings::{SettingsStore, secret};

pub struct Metadata {
    pub mb: MusicBrainz,
    pub caa: CoverArtArchive,
    pub deezer: Deezer,
    pub listenbrainz: jammie_metadata::ListenBrainz,
    pub lrclib: jammie_metadata::LrcLib,
    pub wikidata: Wikidata,
    pub acoustid: Option<AcoustId>,
    pub lastfm: Option<LastFm>,
    pub discogs: Option<Discogs>,
    pub rym: Option<Rym>,
}

pub struct Integrations {
    pub version: u64,
    pub meta: Metadata,
    pub sources: crate::remote::SourcesSlot,
}

impl Integrations {
    /// Last.fm session key + username when the account is connected.
    pub fn lastfm_session(&self, settings: &SettingsStore) -> Option<(String, String)> {
        let key = settings.secret(secret::LASTFM_SESSION)?;
        let user = settings.get().integrations.lastfm_username?;
        self.meta.lastfm.as_ref()?;
        Some((key, user))
    }
}

#[derive(Clone)]
pub struct IntegrationsHandle {
    /// Sign-in flows in progress and token refresh locks (survive client rebuilds).
    pub oauth: crate::oauth::OauthState,
    current: Arc<ArcSwapOption<Integrations>>,
    build_lock: Arc<std::sync::Mutex<()>>,
    client: reqwest::Client,
    cache: ProviderCache,
    ytdlp: String,
    work_dir: std::path::PathBuf,
}

impl IntegrationsHandle {
    pub fn new(client: reqwest::Client, cache: ProviderCache, ytdlp: String, work_dir: std::path::PathBuf) -> Self {
        Self {
            oauth: crate::oauth::OauthState::new(),
            current: Arc::new(ArcSwapOption::empty()),
            build_lock: Arc::new(std::sync::Mutex::new(())),
            client,
            cache,
            ytdlp,
            work_dir,
        }
    }

    /// Current clients (rebuilt when the settings version changed).
    pub fn get(&self, settings: &SettingsStore) -> Arc<Integrations> {
        let v = settings.version();
        if let Some(cur) = self.current.load_full() {
            if cur.version == v {
                return cur;
            }
        }
        let _g = self.build_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cur) = self.current.load_full() {
            if cur.version == v {
                return cur;
            }
        }
        let built = Arc::new(self.build(settings, v));
        self.current.store(Some(built.clone()));
        built
    }

    fn build(&self, settings: &SettingsStore, version: u64) -> Integrations {
        let s = settings.get();
        let i = &s.integrations;
        let c = self.client.clone();
        let cache = self.cache.clone();
        let meta = Metadata {
            mb: MusicBrainz::new(c.clone(), cache.clone()),
            caa: CoverArtArchive::new(c.clone()),
            deezer: Deezer::new(c.clone(), cache.clone()),
            listenbrainz: jammie_metadata::ListenBrainz::new(c.clone(), cache.clone()),
            lrclib: jammie_metadata::LrcLib::new(c.clone(), cache.clone()),
            wikidata: Wikidata::new(c.clone(), cache.clone()),
            acoustid: settings.secret(secret::ACOUSTID_KEY).map(|k| AcoustId::new(c.clone(), k)),
            lastfm: i
                .lastfm_api_key
                .clone()
                .filter(|k| !k.is_empty())
                .map(|k| LastFm::new(c.clone(), cache.clone(), k, settings.secret(secret::LASTFM_SECRET))),
            discogs: settings.secret(secret::DISCOGS_TOKEN).map(|t| Discogs::new(c.clone(), cache.clone(), t)),
            rym: i.rym_enabled.then(|| {
                Rym::new(
                    c.clone(),
                    cache.clone(),
                    settings.secret(secret::RYM_COOKIE),
                    Duration::from_secs(i.rym_min_interval_secs.max(10) as u64),
                )
            }),
        };
        let sources = crate::remote::build_sources(settings, &self.client, &self.cache, &self.ytdlp, &self.work_dir, &self.oauth);
        Integrations { version, meta, sources }
    }
}
