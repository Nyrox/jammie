//! The aggregate the server talks to: all providers, yt-dlp, the provider priority, stream
//! resolution and downloads (including Spotify → playable provider resolution and Bandcamp
//! purchased-FLAC downloads).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::join_all;
use jammie_api::{ProviderResults, RemoteAlbum, RemoteProvider, RemoteSearchResponse, RemoteTrack};
use jammie_core::cache::ProviderCache;
use jammie_core::{Error, Result, text};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::bandcamp::{Bandcamp, BandcampPurchase, ItemId};
use crate::matcher::{self, AlbumQuery, TrackQuery};
use crate::soundcloud::SoundCloud;
use crate::spotify::Spotify;
use crate::ytdlp::{DownloadOptions, DownloadProgress, DownloadedItem, ResolvedStream, YtDlp, YtInfo};
use crate::ytmusic::{self, YouTubeMusic};
use crate::{ParsedUrl, Provider, RemotePlaylist, SearchKinds, UrlKind};

/// A user's OAuth access token for a provider, kept fresh by the server (which owns the refresh
/// token and persists rotations). Provider clients ask for it on every request, so a refreshed
/// token is used without rebuilding them.
#[async_trait::async_trait]
pub trait TokenSource: Send + Sync {
    /// An account is connected.
    fn is_connected(&self) -> bool;
    /// A valid access token (refreshed first when it is about to expire); `None` when no
    /// account is connected.
    async fn access_token(&self) -> Result<Option<String>>;
    /// The provider rejected the current token: refresh it now.
    async fn refresh(&self) -> Result<Option<String>>;
}

/// Optional [`TokenSource`] for [`SourcesConfig`]. Compared by identity; never serialized.
#[derive(Clone, Default)]
pub struct UserAuth(pub Option<Arc<dyn TokenSource>>);

impl UserAuth {
    pub fn new(src: Arc<dyn TokenSource>) -> Self {
        Self(Some(src))
    }

    /// The source, if an account is currently connected.
    pub fn connected(&self) -> Option<&Arc<dyn TokenSource>> {
        self.0.as_ref().filter(|s| s.is_connected())
    }
}

impl std::fmt::Debug for UserAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "UserAuth(Some)" } else { "UserAuth(None)" })
    }
}

impl PartialEq for UserAuth {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Base URL overrides for provider APIs (mock servers in tests). `None` = the real service.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiBases {
    /// Default `https://api.spotify.com/v1`.
    pub spotify_api: Option<String>,
    /// Default `https://accounts.spotify.com` (client-credentials tokens).
    pub spotify_accounts: Option<String>,
}

/// Everything the sources need from server settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourcesConfig {
    /// yt-dlp binary (path or name on PATH). A self-updated copy in `work_dir/bin` wins.
    pub ytdlp_binary: String,
    /// Writable directory for yt-dlp self-updates and scratch files.
    pub work_dir: PathBuf,
    /// ffmpeg binary or directory for yt-dlp's post-processing.
    pub ffmpeg: Option<String>,
    /// Netscape cookies file for YouTube (avoids "confirm you're not a bot").
    pub youtube_cookies_file: Option<PathBuf>,
    /// `oauth_token` cookie of the user's soundcloud.com session (their account's own data).
    pub soundcloud_oauth_token: Option<String>,
    /// Value of the bandcamp.com `identity` cookie (fan collection + purchased downloads).
    pub bandcamp_identity_cookie: Option<String>,
    pub spotify_client_id: Option<String>,
    /// Optional with a connected account: app-only (client credentials) fallback.
    pub spotify_client_secret: Option<String>,
    /// Spotify account connected with Authorization Code + PKCE (preferred over client
    /// credentials for catalog requests; also reads the user's private playlists).
    #[serde(skip)]
    pub spotify_user_auth: UserAuth,
    pub api_bases: ApiBases,
    /// Provider preference for matching/resolution (Spotify is ignored). Missing providers
    /// are appended in the default order Bandcamp > SoundCloud > YouTube.
    pub priority: Vec<RemoteProvider>,
    /// Providers switched off by the operator.
    pub disabled: Vec<RemoteProvider>,
    /// Format for purchased Bandcamp downloads (`flac`, `alac`, `mp3-320`, …).
    pub bandcamp_purchase_format: String,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            ytdlp_binary: "yt-dlp".into(),
            work_dir: std::env::temp_dir().join("jammie-sources"),
            ffmpeg: None,
            youtube_cookies_file: None,
            soundcloud_oauth_token: None,
            bandcamp_identity_cookie: None,
            spotify_client_id: None,
            spotify_client_secret: None,
            spotify_user_auth: UserAuth::default(),
            api_bases: ApiBases::default(),
            priority: vec![],
            disabled: vec![],
            bandcamp_purchase_format: "flac".into(),
        }
    }
}

const DEFAULT_PRIORITY: [RemoteProvider; 3] = [RemoteProvider::Bandcamp, RemoteProvider::Soundcloud, RemoteProvider::Youtube];
const ALL: [RemoteProvider; 4] = [RemoteProvider::Youtube, RemoteProvider::Soundcloud, RemoteProvider::Bandcamp, RemoteProvider::Spotify];

pub struct Sources {
    youtube: YouTubeMusic,
    soundcloud: SoundCloud,
    bandcamp: Bandcamp,
    spotify: Spotify,
    ytdlp: Arc<YtDlp>,
    priority: Vec<RemoteProvider>,
    disabled: Vec<RemoteProvider>,
    purchase_format: String,
}

impl Sources {
    pub fn new(client: reqwest::Client, cache: ProviderCache, cfg: SourcesConfig) -> Self {
        let binary = if cfg.ytdlp_binary.trim().is_empty() { "yt-dlp".to_string() } else { cfg.ytdlp_binary.clone() };
        let mut ytdlp = YtDlp::new(binary, cfg.work_dir.clone(), cfg.youtube_cookies_file.clone()).with_client(client.clone());
        if let Some(f) = cfg.ffmpeg.as_ref().filter(|f| !f.trim().is_empty()) {
            ytdlp = ytdlp.with_ffmpeg(f.clone());
        }
        let mut priority: Vec<RemoteProvider> = vec![];
        for p in cfg.priority.iter().chain(DEFAULT_PRIORITY.iter()) {
            if *p != RemoteProvider::Spotify && !priority.contains(p) {
                priority.push(*p);
            }
        }
        let fmt = cfg.bandcamp_purchase_format.trim().to_ascii_lowercase();
        Self {
            youtube: YouTubeMusic::new(client.clone(), cache.clone()),
            soundcloud: SoundCloud::new(client.clone(), cache.clone(), cfg.soundcloud_oauth_token),
            bandcamp: Bandcamp::new(client.clone(), cache.clone(), cfg.bandcamp_identity_cookie),
            spotify: Spotify::new(client, cache, cfg.spotify_client_id, cfg.spotify_client_secret)
                .with_user_auth(cfg.spotify_user_auth.0)
                .with_endpoints(cfg.api_bases.spotify_api, cfg.api_bases.spotify_accounts),
            ytdlp: Arc::new(ytdlp),
            priority,
            disabled: cfg.disabled,
            purchase_format: if crate::bandcamp::PURCHASE_FORMATS.contains(&fmt.as_str()) { fmt } else { "flac".into() },
        }
    }

    pub fn youtube(&self) -> &YouTubeMusic {
        &self.youtube
    }
    pub fn soundcloud(&self) -> &SoundCloud {
        &self.soundcloud
    }
    pub fn bandcamp(&self) -> &Bandcamp {
        &self.bandcamp
    }
    pub fn spotify(&self) -> &Spotify {
        &self.spotify
    }
    pub fn ytdlp(&self) -> &Arc<YtDlp> {
        &self.ytdlp
    }

    /// Provider has what it needs to work (credentials where required).
    pub fn is_configured(&self, p: RemoteProvider) -> bool {
        match p {
            RemoteProvider::Youtube | RemoteProvider::Bandcamp => true,
            RemoteProvider::Soundcloud => self.soundcloud.is_configured(),
            RemoteProvider::Spotify => self.spotify.is_configured(),
        }
    }

    /// A Spotify account is connected (app-only credentials don't count: Spotify refuses most
    /// of what they ask for).
    pub fn spotify_connected(&self) -> bool {
        self.spotify.uses_user_account()
    }

    /// Configured and not disabled.
    pub fn enabled(&self) -> Vec<RemoteProvider> {
        ALL.into_iter().filter(|p| !self.disabled.contains(p) && self.is_configured(*p)).collect()
    }

    /// Enabled playable providers in preference order (never Spotify).
    pub fn priority(&self) -> Vec<RemoteProvider> {
        let enabled = self.enabled();
        self.priority.iter().copied().filter(|p| enabled.contains(p)).collect()
    }

    /// The provider, if enabled.
    pub fn provider(&self, p: RemoteProvider) -> Option<&dyn Provider> {
        if !self.enabled().contains(&p) {
            return None;
        }
        Some(self.provider_any(p))
    }

    fn provider_any(&self, p: RemoteProvider) -> &dyn Provider {
        match p {
            RemoteProvider::Youtube => &self.youtube,
            RemoteProvider::Soundcloud => &self.soundcloud,
            RemoteProvider::Bandcamp => &self.bandcamp,
            RemoteProvider::Spotify => &self.spotify,
        }
    }

    fn require(&self, p: RemoteProvider) -> Result<&dyn Provider> {
        self.provider(p).ok_or_else(|| {
            if self.disabled.contains(&p) {
                Error::NotConfigured(format!("{} is disabled", crate::provider_name(p)))
            } else {
                Error::NotConfigured(format!("{} is not configured (Settings → Integrations)", crate::provider_name(p)))
            }
        })
    }

    /// Recognise a URL of any provider (no network access; disabled providers included).
    pub fn parse_url(&self, url: &str) -> Option<ParsedUrl> {
        crate::spotify::parse_spotify_url(url)
            .or_else(|| ytmusic::parse_youtube_url(url))
            .or_else(|| crate::soundcloud::parse_soundcloud_url(url))
            .or_else(|| crate::bandcamp::parse_bandcamp_url(url))
    }

    pub async fn search(&self, p: RemoteProvider, q: &str, kinds: SearchKinds, limit: usize) -> Result<ProviderResults> {
        self.require(p)?.search(q, kinds, limit).await
    }

    /// Search several providers (default: all enabled) concurrently. Failures are reported per
    /// provider in `error`, never as a whole.
    pub async fn search_all(&self, q: &str, kinds: SearchKinds, providers: &[RemoteProvider], limit: usize) -> RemoteSearchResponse {
        let list: Vec<RemoteProvider> = if providers.is_empty() {
            self.enabled()
        } else {
            let mut v = providers.to_vec();
            v.dedup();
            v
        };
        let results = join_all(list.into_iter().map(|p| async move {
            match self.search(p, q, kinds, limit).await {
                Ok(r) => r,
                Err(e) => {
                    let mut r = crate::empty_results(p);
                    // Spotify only adds metadata; when it refuses (not set up, or its app rules
                    // changed: 401/403) that's no error worth showing next to every search.
                    if p == RemoteProvider::Spotify {
                        tracing::debug!(error = %e, "spotify search failed");
                    } else {
                        r.error = Some(e.to_string());
                    }
                    r
                }
            }
        }))
        .await;
        RemoteSearchResponse { results }
    }

    pub async fn track(&self, p: RemoteProvider, id: &str) -> Result<RemoteTrack> {
        self.require(p)?.track(id).await
    }
    pub async fn album(&self, p: RemoteProvider, id: &str) -> Result<RemoteAlbum> {
        self.require(p)?.album(id).await
    }
    pub async fn artist(&self, p: RemoteProvider, id: &str) -> Result<jammie_api::RemoteArtistDetail> {
        self.require(p)?.artist(id).await
    }
    pub async fn playlist(&self, p: RemoteProvider, id: &str) -> Result<RemotePlaylist> {
        self.require(p)?.playlist(id).await
    }

    /// URL yt-dlp should use for a track of a playable provider.
    async fn track_url(&self, p: RemoteProvider, id: &str) -> Result<String> {
        match p {
            RemoteProvider::Youtube => {
                ytmusic::video_id_from(id).map(|v| ytmusic::video_url(&v)).ok_or_else(|| Error::invalid(format!("not a YouTube video: {id}")))
            }
            RemoteProvider::Soundcloud => {
                if id.contains("soundcloud.com") {
                    Ok(id.to_string())
                } else if id.chars().all(|c| c.is_ascii_digit()) && !id.is_empty() {
                    // The permalink when the API answers; otherwise let yt-dlp resolve the id.
                    match self.soundcloud.track(id).await {
                        Ok(t) => Ok(t.url),
                        Err(_) => Ok(format!("https://api.soundcloud.com/tracks/{id}")),
                    }
                } else {
                    Err(Error::invalid(format!("not a SoundCloud track: {id}")))
                }
            }
            RemoteProvider::Bandcamp => self.bandcamp.canonical_url(id).await,
            RemoteProvider::Spotify => Err(Error::invalid("Spotify tracks are not playable; resolve them first")),
        }
    }

    /// A playable stream for a track. Spotify → `Error::Invalid` (resolve via the matcher).
    pub async fn resolve_stream(&self, p: RemoteProvider, id: &str) -> Result<ResolvedStream> {
        match p {
            RemoteProvider::Spotify => Err(Error::invalid("Spotify tracks are metadata only; resolve to another provider to play")),
            RemoteProvider::Bandcamp => {
                self.require(p)?;
                self.bandcamp.resolve_stream(id).await
            }
            RemoteProvider::Youtube | RemoteProvider::Soundcloud => {
                if self.disabled.contains(&p) {
                    return Err(Error::NotConfigured(format!("{} is disabled", crate::provider_name(p))));
                }
                let url = self.track_url(p, id).await?;
                self.ytdlp.resolve_stream(&url).await
            }
        }
    }

    /// Best playable match for a (Spotify) track, if confident.
    pub async fn resolve_playable(&self, t: &RemoteTrack) -> Result<Option<RemoteTrack>> {
        if t.streamable {
            return Ok(Some(t.clone()));
        }
        let found = matcher::resolve_track(self, &TrackQuery::from_remote(t), &[], 3).await?;
        Ok(found.into_iter().find(|r| r.score >= matcher::CONFIDENT).map(|r| r.track))
    }

    fn purchase_format(&self, opts: &DownloadOptions) -> String {
        match opts.format.as_str() {
            "mp3" => "mp3-320".into(),
            "m4a" | "aac" => "aac-hi".into(),
            "opus" => "vorbis".into(),
            _ => self.purchase_format.clone(),
        }
    }

    /// Download one track. Spotify tracks are resolved to a playable provider first and the
    /// result is tagged with Spotify's metadata; owned Bandcamp tracks come from the purchase.
    pub async fn download_track<F>(&self, p: RemoteProvider, id: &str, dest: &Path, opts: &DownloadOptions, progress: F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        let opts = DownloadOptions { playlist: false, ..opts.clone() };
        match p {
            RemoteProvider::Spotify => {
                let meta = self.track(p, id).await?;
                let Some(target) = self.resolve_playable(&meta).await? else {
                    return Err(Error::not_found(format!("no confident match for “{} – {}” on any enabled provider", meta.artist, meta.title)));
                };
                let mut items = Box::pin(self.download_track(target.provider, &target.id, dest, &opts, progress)).await?;
                for it in &mut items {
                    apply_track_meta(&mut it.info, &meta, true);
                }
                Ok(items)
            }
            RemoteProvider::Bandcamp => {
                self.require(p)?;
                if let Some(purchase) = self.bandcamp.find_purchase(id).await.unwrap_or(None) {
                    match self.download_purchase(&purchase, &opts, dest, &progress).await {
                        Ok(items) => return Ok(items),
                        Err(e) => tracing::warn!(error = %e, "bandcamp purchase download failed; falling back to the stream"),
                    }
                }
                let url = self.track_url(p, id).await?;
                let meta = self.bandcamp.track(id).await.ok();
                let mut items = self.ytdlp.download(&url, dest, &opts, progress).await?;
                if let Some(meta) = meta {
                    for it in &mut items {
                        apply_track_meta(&mut it.info, &meta, false);
                    }
                }
                Ok(items)
            }
            RemoteProvider::Youtube | RemoteProvider::Soundcloud => {
                if self.disabled.contains(&p) {
                    return Err(Error::NotConfigured(format!("{} is disabled", crate::provider_name(p))));
                }
                let url = self.track_url(p, id).await?;
                self.ytdlp.download(&url, dest, &opts, progress).await
            }
        }
    }

    /// Download a whole album/release; files are tagged with the provider's album metadata.
    pub async fn download_album<F>(&self, p: RemoteProvider, id: &str, dest: &Path, opts: &DownloadOptions, progress: F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        self.download_album_dyn(p, id, dest, opts, &progress).await
    }

    /// Non-generic body: the Spotify branch recurses, and a generic recursion with `&progress`
    /// would instantiate `F`, `&F`, `&&F`, … forever.
    async fn download_album_dyn(
        &self,
        p: RemoteProvider,
        id: &str,
        dest: &Path,
        opts: &DownloadOptions,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<Vec<DownloadedItem>> {
        let opts = DownloadOptions { playlist: true, ..opts.clone() };
        let album = self.album(p, id).await?;
        match p {
            RemoteProvider::Spotify => {
                let q = AlbumQuery::from_remote(&album);
                let found = matcher::resolve_album(self, &q, &[], 3).await.unwrap_or_default();
                if let Some(best) = found.into_iter().find(|r| r.score >= matcher::CONFIDENT) {
                    let mut items = Box::pin(self.download_album_dyn(best.album.provider, &best.album.id, dest, &opts, progress)).await?;
                    retag_with_album(&mut items, &album, true);
                    return Ok(items);
                }
                // No confident album match: resolve track by track.
                self.download_tracks(&album.tracks, dest, &opts, progress).await
            }
            RemoteProvider::Bandcamp => {
                if let Some(purchase) = self.bandcamp.find_purchase(id).await.unwrap_or(None) {
                    match self.download_purchase(&purchase, &opts, dest, progress).await {
                        Ok(mut items) => {
                            retag_with_album(&mut items, &album, false);
                            return Ok(items);
                        }
                        Err(e) => tracing::warn!(error = %e, "bandcamp purchase download failed; falling back to the stream"),
                    }
                }
                let mut items = self.ytdlp.download(&bandcamp_page_url(&album, &self.bandcamp, id).await?, dest, &opts, progress).await?;
                retag_with_album(&mut items, &album, false);
                Ok(items)
            }
            RemoteProvider::Youtube | RemoteProvider::Soundcloud => {
                let url = album.url.clone();
                let mut items = self.ytdlp.download(&url, dest, &opts, progress).await?;
                retag_with_album(&mut items, &album, false);
                Ok(items)
            }
        }
    }

    /// Download a playlist: YouTube/SoundCloud via yt-dlp, Spotify track by track.
    pub async fn download_playlist<F>(&self, p: RemoteProvider, id: &str, dest: &Path, opts: &DownloadOptions, progress: F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        let pl = self.playlist(p, id).await?;
        match p {
            RemoteProvider::Spotify | RemoteProvider::Bandcamp => self.download_tracks(&pl.tracks, dest, opts, &progress).await,
            _ => self.ytdlp.download(&pl.url, dest, &DownloadOptions { playlist: true, ..opts.clone() }, progress).await,
        }
    }

    /// Download whatever a provider URL points at.
    pub async fn download_url<F>(&self, url: &str, dest: &Path, opts: &DownloadOptions, progress: F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        let parsed = self.parse_url(url).ok_or_else(|| Error::invalid(format!("unsupported URL: {url}")))?;
        match parsed.kind {
            UrlKind::Track => self.download_track(parsed.provider, &parsed.id, dest, opts, progress).await,
            UrlKind::Album => self.download_album(parsed.provider, &parsed.id, dest, opts, progress).await,
            UrlKind::Playlist => {
                // SoundCloud sets may be albums: tag them as such when the API answers (the lookup
                // is cached), otherwise let yt-dlp download the set.
                if parsed.provider == RemoteProvider::Soundcloud {
                    if self.soundcloud.album(&parsed.id).await.is_ok() {
                        self.download_album(parsed.provider, &parsed.id, dest, opts, progress).await
                    } else {
                        self.ytdlp.download(&parsed.id, dest, &DownloadOptions { playlist: true, ..opts.clone() }, progress).await
                    }
                } else {
                    self.download_playlist(parsed.provider, &parsed.id, dest, opts, progress).await
                }
            }
            UrlKind::Artist => Err(Error::invalid("that is an artist page; download one of their releases instead")),
        }
    }

    /// Download tracks one by one (resolving non-playable ones), continuing past failures.
    async fn download_tracks<F>(&self, tracks: &[RemoteTrack], dest: &Path, opts: &DownloadOptions, progress: &F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync + ?Sized,
    {
        let total = tracks.len() as u32;
        let mut out = Vec::new();
        let mut first_err = None;
        for (i, t) in tracks.iter().enumerate() {
            let idx = i as u32;
            let wrap = |pr: DownloadProgress| {
                progress(DownloadProgress {
                    index: idx + 1,
                    total,
                    fraction: (idx as f32 + pr.fraction.clamp(0.0, 1.0)) / total.max(1) as f32,
                    title: Some(t.title.clone()),
                })
            };
            match Box::pin(self.download_track(t.provider, &t.id, dest, opts, wrap)).await {
                Ok(mut items) => {
                    for it in &mut items {
                        apply_track_meta(&mut it.info, t, t.provider == RemoteProvider::Spotify);
                        it.info.playlist_index = Some(idx as i32 + 1);
                    }
                    out.extend(items);
                }
                Err(e) => {
                    tracing::warn!(error = %e, track = %t.title, "track download failed");
                    first_err.get_or_insert(e);
                }
            }
        }
        if out.is_empty()
            && let Some(e) = first_err
        {
            return Err(e);
        }
        Ok(out)
    }

    pub async fn download_purchase<F>(&self, p: &BandcampPurchase, opts: &DownloadOptions, dest: &Path, progress: &F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync + ?Sized,
    {
        let format = self.purchase_format(opts);
        let title = p.title.clone();
        let files = self
            .bandcamp
            .download_purchase(p, &format, dest, |done, total| {
                let fraction = total.filter(|t| *t > 0).map(|t| done as f32 / t as f32).unwrap_or(0.0);
                progress(DownloadProgress { index: 1, total: 1, fraction, title: Some(title.clone()) })
            })
            .await?;
        let ext = files.first().and_then(|f| f.extension()).and_then(|e| e.to_str()).map(str::to_string);
        Ok(files
            .into_iter()
            .enumerate()
            .map(|(i, path)| {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
                let info = YtInfo {
                    id: p.id.clone(),
                    title: stem.clone(),
                    artist: Some(p.artist.clone()),
                    artists: vec![p.artist.clone()],
                    album: (p.item_type == "album").then(|| p.title.clone()),
                    album_artist: Some(p.artist.clone()),
                    track_number: track_number_from_filename(&stem).or((p.item_type == "album").then_some(i as i32 + 1)),
                    thumbnail: p.artwork_url.clone(),
                    webpage_url: p.url.clone(),
                    extractor: Some("BandcampPurchase".into()),
                    playlist_title: Some(p.title.clone()),
                    playlist_index: Some(i as i32 + 1),
                    codec: Some(format.clone()),
                    ext: ext.clone(),
                    ..Default::default()
                };
                DownloadedItem { path, info }
            })
            .collect())
    }
}

/// Discography entries carry an embed URL; yt-dlp needs the release page.
async fn bandcamp_page_url(album: &RemoteAlbum, bc: &Bandcamp, id: &str) -> Result<String> {
    if album.url.contains("EmbeddedPlayer") { bc.canonical_url(id).await } else { Ok(album.url.clone()) }
}

/// "Artist - Album - 03 Title" (Bandcamp zip naming) → 3.
fn track_number_from_filename(stem: &str) -> Option<i32> {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|\s-\s)(\d{1,3})\s").unwrap());
    RE.captures_iter(stem).last().and_then(|c| c[1].parse().ok())
}

/// Overwrite (authoritative) or fill (non-authoritative) downloaded metadata from a track.
fn apply_track_meta(info: &mut YtInfo, t: &RemoteTrack, authoritative: bool) {
    fn set<T: Clone>(slot: &mut Option<T>, v: &Option<T>, force: bool) {
        if v.is_some() && (force || slot.is_none()) {
            *slot = v.clone();
        }
    }
    if authoritative || info.track.is_none() {
        info.track = Some(t.title.clone());
        info.title = t.title.clone();
    }
    if authoritative || info.artist.is_none() {
        info.artist = Some(t.artist.clone());
        info.artists = t.artists.clone();
    }
    set(&mut info.album, &t.album, authoritative);
    set(&mut info.track_number, &t.track_number, authoritative);
    set(&mut info.disc_number, &t.disc_number, authoritative);
    set(&mut info.release_year, &t.year, authoritative);
    set(&mut info.thumbnail, &t.artwork_url, authoritative);
    set(&mut info.isrc, &t.isrc, authoritative);
}

/// Match downloaded entries to the album's tracks (by provider id, playlist index, then title)
/// and tag them.
fn retag_with_album(items: &mut [DownloadedItem], album: &RemoteAlbum, authoritative: bool) {
    let n = album.tracks.len();
    let count = items.len();
    let mut used = vec![false; n];
    for it in items.iter_mut() {
        let by_id = album.tracks.iter().position(|t| {
            t.id == it.info.id || ItemId::parse(&t.id).is_some_and(|i| i.id.to_string() == it.info.id) || ytmusic::video_id_from(&t.id).is_some_and(|v| v == it.info.id)
        });
        let by_title = || {
            let title = it.info.track.clone().unwrap_or_else(|| it.info.title.clone());
            album
                .tracks
                .iter()
                .enumerate()
                .filter(|(i, _)| !used[*i])
                .map(|(i, t)| (i, text::title_similarity(&title, &t.title)))
                .filter(|(_, s)| *s >= 0.75)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        // When the downloaded set has the same size as the tracklist, the index is reliable.
        let by_index = || {
            it.info
                .playlist_index
                .filter(|i| *i >= 1 && (*i as usize) <= n && (authoritative || count == n))
                .map(|i| i as usize - 1)
                .filter(|i| !used[*i])
        };
        let Some(idx) = by_id.or_else(by_title).or_else(by_index) else { continue };
        used[idx] = true;
        let t = &album.tracks[idx];
        apply_track_meta(&mut it.info, t, authoritative);
        it.info.album = Some(album.title.clone());
        it.info.album_artist = Some(album.artist.clone());
        if it.info.track_number.is_none() || authoritative {
            it.info.track_number = t.track_number.or(Some(idx as i32 + 1));
        }
        if authoritative || it.info.release_date.is_none() {
            it.info.release_date = album.release_date.clone().or(it.info.release_date.take());
        }
        if authoritative || it.info.release_year.is_none() {
            it.info.release_year = album.year.or(it.info.release_year);
        }
        if album.artwork_url.is_some() {
            it.info.thumbnail = album.artwork_url.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(cfg: SourcesConfig) -> Sources {
        Sources::new(jammie_core::http::build_client("t"), ProviderCache::memory_only(), cfg)
    }

    #[test]
    fn enabled_and_priority() {
        // SoundCloud needs no setup; Spotify does.
        let s = sources(SourcesConfig::default());
        assert_eq!(s.enabled(), vec![RemoteProvider::Youtube, RemoteProvider::Soundcloud, RemoteProvider::Bandcamp]);
        assert_eq!(s.priority(), vec![RemoteProvider::Bandcamp, RemoteProvider::Soundcloud, RemoteProvider::Youtube]);
        assert!(s.provider(RemoteProvider::Spotify).is_none());
        let s = sources(SourcesConfig {
            spotify_client_id: Some("id".into()),
            spotify_client_secret: Some("secret".into()),
            priority: vec![RemoteProvider::Youtube, RemoteProvider::Spotify],
            disabled: vec![RemoteProvider::Bandcamp],
            ..Default::default()
        });
        assert_eq!(s.enabled(), vec![RemoteProvider::Youtube, RemoteProvider::Soundcloud, RemoteProvider::Spotify]);
        assert_eq!(s.priority(), vec![RemoteProvider::Youtube, RemoteProvider::Soundcloud]);
    }

    #[test]
    fn url_dispatch() {
        let s = sources(SourcesConfig::default());
        let k = |u: &str| s.parse_url(u).map(|p| (p.provider, p.kind));
        assert_eq!(k("https://open.spotify.com/album/1DFixLWuPkv3KT3TnV35m3"), Some((RemoteProvider::Spotify, UrlKind::Album)));
        assert_eq!(k("https://music.youtube.com/watch?v=xtxjm7ciwmc"), Some((RemoteProvider::Youtube, UrlKind::Track)));
        assert_eq!(k("https://soundcloud.com/forss/flickermood"), Some((RemoteProvider::Soundcloud, UrlKind::Track)));
        assert_eq!(k("https://kinogroup.bandcamp.com/album/--5"), Some((RemoteProvider::Bandcamp, UrlKind::Album)));
        assert_eq!(k("https://example.org/foo"), None);
    }

    #[tokio::test]
    async fn spotify_is_never_streamed_and_its_search_errors_are_hidden() {
        let s = sources(SourcesConfig { disabled: vec![RemoteProvider::Soundcloud], ..Default::default() });
        assert!(matches!(s.resolve_stream(RemoteProvider::Spotify, "abc").await, Err(Error::Invalid(_))));
        let r = s.search_all("x", SearchKinds::ALL, &[RemoteProvider::Spotify, RemoteProvider::Soundcloud], 5).await;
        assert_eq!(r.results.len(), 2);
        // Spotify only adds metadata: its failures aren't shown.
        assert!(r.results[0].error.is_none(), "{:?}", r.results[0].error);
        assert!(r.results[1].error.as_deref().is_some_and(|e| e.contains("disabled")), "{:?}", r.results[1].error);
    }

    #[test]
    fn retagging() {
        let mut album = crate::remote_album(RemoteProvider::Bandcamp, "a:1:2".into(), "u".into(), "Кино".into(), "Кино".into());
        album.year = Some(2021);
        album.release_date = Some("2021-01-12".into());
        for (i, title) in ["Жду ответа", "Красно-жёлтые дни"].iter().enumerate() {
            let mut t = crate::remote_track(RemoteProvider::Bandcamp, format!("t:1:{}", 100 + i), "u".into(), title.to_string(), vec!["Кино".into()]);
            t.track_number = Some(i as i32 + 1);
            album.tracks.push(t);
        }
        let mut items = vec![
            DownloadedItem { path: "b.mp3".into(), info: YtInfo { id: "101".into(), title: "whatever".into(), ..Default::default() } },
            DownloadedItem {
                path: "a.flac".into(),
                info: YtInfo { id: "a:1:2".into(), title: "Кино - Кино - 01 Жду ответа".into(), track: Some("Жду ответа".into()), ..Default::default() },
            },
        ];
        retag_with_album(&mut items, &album, false);
        assert_eq!(items[0].info.track.as_deref(), Some("Красно-жёлтые дни"));
        assert_eq!(items[0].info.track_number, Some(2));
        assert_eq!(items[1].info.track_number, Some(1));
        assert_eq!(items[1].info.album.as_deref(), Some("Кино"));
        assert_eq!(items[1].info.release_year, Some(2021));
        assert_eq!(track_number_from_filename("Кино - Кино - 03 Нам с тобой"), Some(3));
        assert_eq!(track_number_from_filename("Sigur Rós - ( ) - 08 Untitled 8"), Some(8));
    }

    #[tokio::test]
    #[ignore = "live network"]
    async fn live_resolution() {
        let s = sources(SourcesConfig::default());
        let q = TrackQuery {
            title: "Жду ответа".into(),
            artist: "Кино".into(),
            album: Some("Кино".into()),
            duration_ms: Some(356_000),
            isrc: None,
        };
        let r = matcher::resolve_track(&s, &q, &[], 5).await.unwrap();
        assert!(!r.is_empty());
        assert!(r[0].score >= matcher::CONFIDENT, "{:?}", r[0]);
        let best = r.iter().find(|r| r.track.provider == RemoteProvider::Bandcamp).expect("bandcamp candidate");
        let stream = s.resolve_stream(RemoteProvider::Bandcamp, &best.track.id).await.unwrap();
        assert!(stream.url.starts_with("https://"));
        let a = matcher::resolve_album(&s, &AlbumQuery { title: "Souvlaki".into(), artist: "Slowdive".into(), year: Some(1994), track_count: None }, &[], 3)
            .await
            .unwrap();
        assert!(a[0].score >= matcher::CONFIDENT, "{:?}", a[0]);
    }

    #[test]
    fn spotify_meta_is_authoritative() {
        let mut t = crate::remote_track(RemoteProvider::Spotify, "sp".into(), "u".into(), "Группа крови".into(), vec!["Кино".into()]);
        t.isrc = Some("RUA108800001".into());
        t.album = Some("Группа крови".into());
        t.track_number = Some(1);
        let mut info = YtInfo { title: "Kino - Gruppa Krovi (Official Video)".into(), album: Some("Hits".into()), ..Default::default() };
        apply_track_meta(&mut info, &t, true);
        assert_eq!(info.title, "Группа крови");
        assert_eq!(info.album.as_deref(), Some("Группа крови"));
        assert_eq!(info.isrc.as_deref(), Some("RUA108800001"));
    }
}
