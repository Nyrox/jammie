//! Acquisition from remote providers: download tracks/albums/playlists (YouTube, SoundCloud,
//! Bandcamp; Spotify items are resolved to one of those first) into the library through the
//! regular ingest pipeline, so downloads get the same analysis, matching and enrichment as
//! uploads. Provider metadata is passed as ingest hints and wins over whatever tags the
//! downloaded file has.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jammie_api::*;
use jammie_core::{Error, Result};
use jammie_sources::matcher::{AlbumQuery, CONFIDENT, TrackQuery, resolve_album, resolve_track};
use jammie_sources::{DownloadOptions, DownloadProgress, DownloadedItem, UrlKind, YtInfo};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::remote::provider_str;
use crate::ingest::{ExternalRef, Hints, ImportSession};
use crate::jobs::{Class, EnqueueOpts, JobCtx, JobSpec};
use crate::state::AppState;

pub const KIND_ITEM: &str = "acquire.item";
pub const KIND_URL: &str = "acquire.url";
pub const KIND_DISCOGRAPHY: &str = "acquire.discography";
pub const KIND_BANDCAMP: &str = "import.bandcamp_collection";

pub fn job_specs() -> Vec<JobSpec> {
    vec![
        crate::job_spec!(KIND_ITEM, Class::Download, 3, job_item),
        crate::job_spec!(KIND_URL, Class::Download, 3, job_url),
        crate::job_spec!(KIND_DISCOGRAPHY, Class::Download, 3, job_discography),
        crate::job_spec!(KIND_BANDCAMP, Class::General, 1, job_bandcamp_collection),
    ]
}

fn kind_str(k: AcquireKind) -> &'static str {
    match k {
        AcquireKind::Track => "track",
        AcquireKind::Album => "album",
        AcquireKind::Playlist => "playlist",
    }
}

// ---------------------------------------------------------------------------------------------
// Enqueue helpers (API + other modules)
// ---------------------------------------------------------------------------------------------

pub async fn enqueue(s: &AppState, req: AcquireRequest, parent: Option<&str>) -> Result<String> {
    let id = req.id.trim().to_string();
    if id.is_empty() || id.len() > 2048 {
        return Err(Error::invalid("id is required"));
    }
    if let Some(a) = &req.target_album_id {
        let a = a.clone();
        s.db.read(move |c| crate::library::ensure_exists(c, EntityType::Album, &a)).await?;
    }
    let title = format!("Download {} from {}", kind_str(req.kind), jammie_sources::provider_name(req.provider));
    let key = format!("acquire:{}:{}:{}", provider_str(req.provider), kind_str(req.kind), id);
    s.jobs
        .enqueue(KIND_ITEM, title, AcquireRequest { id, ..req }, EnqueueOpts { parent_id: parent.map(str::to_string), dedupe_key: Some(key), ..Default::default() })
        .await
}

/// Queue a download of one remote track into the library.
pub async fn enqueue_remote_track(s: &AppState, t: &RemoteTrack, parent: Option<&str>) -> Result<String> {
    enqueue(s, AcquireRequest { provider: t.provider, kind: AcquireKind::Track, id: t.id.clone(), target_album_id: None }, parent).await
}

pub async fn enqueue_url(s: &AppState, url: &str) -> Result<String> {
    let url = url.trim().to_string();
    let integ = s.integrations.get(&s.settings);
    let parsed = integ.sources.parse_url(&url).ok_or_else(|| Error::invalid("not a recognised YouTube, SoundCloud, Bandcamp or Spotify URL"))?;
    if parsed.kind == UrlKind::Artist {
        return Err(Error::invalid("artist pages can't be downloaded as a whole; open the artist and pick releases from the discography"));
    }
    s.jobs
        .enqueue(KIND_URL, format!("Download {url}"), serde_json::json!({ "url": url }), EnqueueOpts { dedupe_key: Some(format!("acquire-url:{url}")), ..Default::default() })
        .await
}

pub async fn enqueue_discography(s: &AppState, req: AcquireDiscographyRequest) -> Result<String> {
    let id = req.entry_id.clone();
    let title: String = s
        .db
        .read(move |c| {
            c.query_row("SELECT ra.title || ' – ' || a.name FROM remote_albums ra JOIN artists a ON a.id = ra.artist_id WHERE ra.id = ?1", [&id], |r| r.get(0))
                .optional()?
                .ok_or_else(|| Error::not_found("discography entry"))
        })
        .await?;
    let key = format!("acquire-disco:{}", req.entry_id);
    s.jobs.enqueue(KIND_DISCOGRAPHY, format!("Download “{title}”"), req, EnqueueOpts { dedupe_key: Some(key), ..Default::default() }).await
}

pub async fn enqueue_bandcamp_collection(s: &AppState) -> Result<String> {
    let integ = s.integrations.get(&s.settings);
    if !integ.sources.bandcamp().has_identity() {
        return Err(Error::NotConfigured("connect Bandcamp (identity cookie) in Settings → Integrations first".into()));
    }
    s.jobs
        .enqueue(KIND_BANDCAMP, "Import Bandcamp collection", serde_json::json!({}), EnqueueOpts { dedupe_key: Some(KIND_BANDCAMP.into()), ..Default::default() })
        .await
}

// ---------------------------------------------------------------------------------------------
// Shared download → ingest pipeline
// ---------------------------------------------------------------------------------------------

/// Removes the temp directory when dropped.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Forward synchronous download progress to the (async) job progress, throttled.
fn progress_forwarder(ctx: &JobCtx, scale: (f32, f32)) -> (impl Fn(DownloadProgress) + Send + Sync + 'static, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = tokio::sync::watch::channel::<Option<DownloadProgress>>(None);
    let state = ctx.state.clone();
    let id = ctx.id.clone();
    let handle = tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            let p = rx.borrow_and_update().clone();
            if let Some(p) = p {
                let frac = scale.0 + (scale.1 - scale.0) * p.fraction.clamp(0.0, 1.0);
                let text = match &p.title {
                    Some(t) if p.total > 1 => format!("Downloading {}/{}: {t}", p.index, p.total),
                    Some(t) => format!("Downloading {t}"),
                    None => format!("Downloading {}/{}", p.index, p.total.max(1)),
                };
                state.jobs.report_progress(&id, frac, Some(text)).await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    (move |p: DownloadProgress| {
        let _ = tx.send(Some(p));
    }, handle)
}

fn format_for(s: &AppState) -> String {
    let f = s.settings.get().library.download_format.trim().to_ascii_lowercase();
    match f.as_str() {
        "best" | "opus" | "m4a" | "mp3" | "flac" => f,
        _ => "best".into(),
    }
}

/// yt-dlp extractor key → provider identity for the stored source.
fn provider_of(info: &YtInfo, fallback: RemoteProvider) -> RemoteProvider {
    let e = info.extractor.as_deref().unwrap_or("").to_ascii_lowercase();
    if e.starts_with("youtube") {
        RemoteProvider::Youtube
    } else if e.starts_with("soundcloud") {
        RemoteProvider::Soundcloud
    } else if e.starts_with("bandcamp") {
        RemoteProvider::Bandcamp
    } else if fallback == RemoteProvider::Spotify {
        RemoteProvider::Youtube
    } else {
        fallback
    }
}

static NOISE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
    regex::Regex::new(
        r"(?i)\s*[\(\[【]\s*(official\s*(music\s*)?(video|audio|visualizer|lyric\s*video)|lyrics?(\s*video)?|audio|hd|hq|4k|m/?v|visualizer|full\s*album)\s*[\)\]】]",
    )
    .unwrap()
});

/// "Artist - Title (Official Video)" → (Some("Artist"), "Title"). Uploader "X - Topic" is
/// YouTube's auto-generated artist channel.
pub fn split_video_title(title: &str, uploader: Option<&str>) -> (Option<String>, String) {
    let clean = NOISE.replace_all(title, "").trim().to_string();
    for sep in [" - ", " – ", " — ", " | "] {
        if let Some((a, t)) = clean.split_once(sep) {
            let (a, t) = (a.trim(), t.trim());
            if !a.is_empty() && !t.is_empty() {
                return (Some(a.to_string()), t.trim_matches(|c| c == '"' || c == '“' || c == '”').to_string());
            }
        }
    }
    let artist = uploader.map(|u| u.trim_end_matches(" - Topic").trim().to_string()).filter(|u| !u.is_empty());
    (artist, clean)
}

#[derive(Debug, Clone, Default)]
struct AlbumContext {
    title: Option<String>,
    artist: Option<String>,
    release_date: Option<String>,
    album_type: Option<AlbumType>,
    mb_release_group_id: Option<String>,
    target_album_id: Option<String>,
    cover_url: Option<String>,
}

fn hints_for(info: &YtInfo, req_provider: RemoteProvider, kind: AcquireKind, album: &AlbumContext, links: &[ExternalRef]) -> Hints {
    let provider = provider_of(info, req_provider);
    let (title, artist) = match (&info.track, &info.artist) {
        (Some(t), Some(a)) => (t.clone(), Some(a.clone())),
        (Some(t), None) => (t.clone(), info.uploader.as_deref().map(|u| u.trim_end_matches(" - Topic").to_string())),
        (None, a) => {
            let (va, vt) = split_video_title(&info.title, info.uploader.as_deref());
            (vt, a.clone().or(va))
        }
    };
    let mut h = Hints {
        title: Some(title.clone()),
        artist: artist.clone(),
        artists: info.artists.clone(),
        album: album.title.clone().or_else(|| info.album.clone()),
        album_artist: album.artist.clone().or_else(|| info.album_artist.clone()),
        track_number: info.track_number.or(if kind != AcquireKind::Track { info.playlist_index } else { None }),
        disc_number: info.disc_number,
        release_date: album.release_date.clone().or_else(|| info.release_date.clone()).or_else(|| info.release_year.map(|y| y.to_string())),
        album_type: album.album_type,
        genres: info.genres.clone(),
        genre_source: Some(provider_str(provider).into()),
        isrc: info.isrc.clone(),
        mb_release_group_id: album.mb_release_group_id.clone(),
        cover_url: album.cover_url.clone().or_else(|| info.thumbnail.clone()),
        provider: Some(provider_str(provider).into()),
        external_id: Some(info.id.clone()).filter(|i| !i.is_empty()),
        external_url: info.webpage_url.clone(),
        target_album_id: album.target_album_id.clone(),
        links: links.to_vec(),
        ..Default::default()
    };
    // A lone video/track without album metadata becomes a single named after itself.
    if h.album.is_none() && kind == AcquireKind::Track {
        h.album = Some(title);
        h.album_type = Some(AlbumType::Single);
        if h.album_artist.is_none() {
            h.album_artist = artist;
        }
    }
    h
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AcquireResult {
    pub downloaded: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub album_ids: Vec<String>,
    pub track_ids: Vec<String>,
    pub failed: Vec<String>,
}

async fn ingest_items(ctx: &JobCtx, items: Vec<DownloadedItem>, provider: RemoteProvider, kind: AcquireKind, album: &AlbumContext, links: &[ExternalRef]) -> Result<AcquireResult> {
    let s = &ctx.state;
    let session = ImportSession::new(s, provider_str(provider), &ctx.id);
    let mut res = AcquireResult { downloaded: items.len(), ..Default::default() };
    let total = items.len().max(1);
    for (i, it) in items.iter().enumerate() {
        ctx.check()?;
        ctx.progress(0.8 + 0.2 * i as f32 / total as f32, format!("Importing {}/{}", i + 1, total)).await;
        let hints = hints_for(&it.info, provider, kind, album, links);
        match session.import(&it.path, Some(&hints)).await {
            Ok(p) => {
                if p.duplicate {
                    res.duplicates += 1;
                } else {
                    res.imported += 1;
                }
                if !res.album_ids.contains(&p.album_id) {
                    res.album_ids.push(p.album_id.clone());
                }
                res.track_ids.push(p.track_id);
            }
            Err(e) => {
                tracing::warn!(error = %e, file = %it.path.display(), "importing a download failed");
                res.failed.push(format!("{}: {e}", it.info.title));
            }
        }
    }
    session.finish().await;
    if res.imported == 0 && res.duplicates == 0 && !res.failed.is_empty() {
        return Err(Error::other(format!("nothing could be imported: {}", res.failed.join("; "))));
    }
    Ok(res)
}

async fn download(ctx: &JobCtx, provider: RemoteProvider, kind: AcquireKind, id: &str, dest: &Path) -> Result<Vec<DownloadedItem>> {
    let s = &ctx.state;
    let sources = s.integrations.get(&s.settings).sources.clone();
    let opts = DownloadOptions { format: format_for(s), ..Default::default() };
    let (progress, forwarder) = progress_forwarder(ctx, (0.05, 0.8));
    let fut = async {
        match kind {
            AcquireKind::Track => sources.download_track(provider, id, dest, &opts, progress).await,
            AcquireKind::Album => sources.download_album(provider, id, dest, &opts, progress).await,
            AcquireKind::Playlist => sources.download_playlist(provider, id, dest, &opts, progress).await,
        }
    };
    let out = tokio::select! {
        r = fut => r,
        _ = ctx.cancel.cancelled() => Err(Error::Cancelled),
    };
    forwarder.abort();
    let items = out?;
    if items.is_empty() {
        return Err(Error::not_found("the provider returned nothing to download"));
    }
    Ok(items)
}

async fn run_item(ctx: &JobCtx, req: &AcquireRequest, mut album: AlbumContext, extra_links: Vec<ExternalRef>) -> Result<AcquireResult> {
    let s = &ctx.state;
    let sources = s.integrations.get(&s.settings).sources.clone();
    // Name the job after what is being downloaded.
    let label = match req.kind {
        AcquireKind::Track => sources.track(req.provider, &req.id).await.ok().map(|t| format!("“{}” by {}", t.title, t.artist)),
        AcquireKind::Album => sources.album(req.provider, &req.id).await.ok().map(|a| {
            if album.cover_url.is_none() {
                album.cover_url = a.artwork_url.clone();
            }
            format!("“{}” by {}", a.title, a.artist)
        }),
        AcquireKind::Playlist => sources.playlist(req.provider, &req.id).await.ok().map(|p| format!("playlist “{}”", p.title)),
    };
    if let Some(l) = &label {
        ctx.set_title(format!("Download {l}")).await;
    }
    if album.target_album_id.is_none() {
        album.target_album_id = req.target_album_id.clone();
    }

    let tmp = TempDir(s.cache.temp_dir()?);
    ctx.progress(0.02, "Starting download").await;
    let (items, provider) = match download(ctx, req.provider, req.kind, &req.id, &tmp.0).await {
        Ok(items) => (items, req.provider),
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        // A track that can't be had from here (DRM, a bot check, removed): the same song elsewhere.
        Err(e) if req.kind == AcquireKind::Track => match download_elsewhere(ctx, req, &tmp.0).await {
            Some(found) => found,
            None => return Err(e),
        },
        Err(e) => return Err(e),
    };

    // Remember where it came from (a Spotify item downloaded from YouTube keeps its Spotify link).
    let mut links = extra_links;
    let entity = match req.kind {
        AcquireKind::Track => Some("track"),
        AcquireKind::Album => Some("album"),
        AcquireKind::Playlist => None,
    };
    if let Some(entity) = entity {
        links.push(ExternalRef { entity: entity.into(), provider: provider_str(req.provider).into(), external_id: req.id.clone(), url: None, name: None });
    }
    let res = ingest_items(ctx, items, provider, req.kind, &album, &links).await?;
    // Imported playlists list this download as a remote track: point them at the library copy.
    // Albums identified earlier list this download as missing: take it off.
    let tidy = s
        .db
        .write(|tx| Ok((crate::playlists::link_remote_items(tx)?, crate::enrich::album::drop_present_everywhere(tx)?)))
        .await;
    match tidy {
        Ok((items, albums)) => tracing::debug!(items, albums, "linked playlist items and updated missing tracks"),
        Err(e) => tracing::warn!(error = %e, "could not link playlist items or update missing tracks"),
    }
    let what = label.unwrap_or_else(|| kind_str(req.kind).to_string());
    s.events.notify("info", format!("Downloaded {what}: {} new, {} already in the library", res.imported, res.duplicates));
    Ok(res)
}

/// The requested track on the other enabled providers (Bandcamp, SoundCloud, YouTube, in the
/// user's priority), tried in turn: the first that downloads wins.
async fn download_elsewhere(ctx: &JobCtx, req: &AcquireRequest, dest: &Path) -> Option<(Vec<DownloadedItem>, RemoteProvider)> {
    let s = &ctx.state;
    let sources = s.integrations.get(&s.settings).sources.clone();
    let t = sources.track(req.provider, &req.id).await.ok()?;
    let q = TrackQuery { title: t.title.clone(), artist: t.artist.clone(), album: t.album.clone(), duration_ms: t.duration_ms, isrc: t.isrc.clone() };
    let providers: Vec<RemoteProvider> =
        sources.priority().into_iter().filter(|p| *p != req.provider && *p != RemoteProvider::Spotify && sources.enabled().contains(p)).collect();
    let found = resolve_track(&sources, &q, &providers, 3).await.ok()?;
    for m in found.into_iter().filter(|m| m.score >= CONFIDENT && jammie_core::text::same_artist(&m.track.artist, &t.artist)) {
        if ctx.cancel.is_cancelled() {
            return None;
        }
        let from = m.track.provider;
        ctx.progress(0.03, format!("Not available there: trying {}", crate::api::remote::provider_str(from))).await;
        match download(ctx, from, AcquireKind::Track, &m.track.id, dest).await {
            Ok(items) => return Some((items, from)),
            Err(e) => tracing::info!(provider = ?from, error = %e, "fallback download failed"),
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------------------------

async fn job_item(ctx: JobCtx) -> Result<Option<Value>> {
    let req: AcquireRequest = ctx.payload()?;
    let res = run_item(&ctx, &req, AlbumContext::default(), vec![]).await?;
    Ok(Some(serde_json::to_value(res)?))
}

#[derive(Debug, Deserialize)]
struct UrlPayload {
    url: String,
}

async fn job_url(ctx: JobCtx) -> Result<Option<Value>> {
    let p: UrlPayload = ctx.payload()?;
    let s = &ctx.state;
    let sources = s.integrations.get(&s.settings).sources.clone();
    let parsed = sources.parse_url(&p.url).ok_or_else(|| Error::invalid(format!("unsupported URL: {}", p.url)))?;
    let kind = match parsed.kind {
        UrlKind::Track => AcquireKind::Track,
        UrlKind::Album => AcquireKind::Album,
        UrlKind::Playlist => AcquireKind::Playlist,
        UrlKind::Artist => return Err(Error::invalid("artist URLs can't be downloaded as a whole")),
    };
    let req = AcquireRequest { provider: parsed.provider, kind, id: parsed.id, target_album_id: None };
    let res = run_item(&ctx, &req, AlbumContext::default(), vec![]).await?;
    Ok(Some(serde_json::to_value(res)?))
}

struct DiscoEntry {
    title: String,
    artist: String,
    album_type: Option<String>,
    release_date: Option<String>,
    year: Option<i32>,
    mb_release_group_id: Option<String>,
    cover_url: Option<String>,
    track_count: Option<i32>,
    library_album_id: Option<String>,
    sources: Vec<DiscographySource>,
}

async fn job_discography(ctx: JobCtx) -> Result<Option<Value>> {
    let req: AcquireDiscographyRequest = ctx.payload()?;
    let s = ctx.state.clone();
    let id = req.entry_id.clone();
    let e = s
        .db
        .read(move |c| {
            c.query_row(
                "SELECT ra.title, a.name, ra.album_type, ra.release_date, ra.year, ra.mb_release_group_id, ra.cover_url, ra.track_count,
                        ra.library_album_id, ra.sources
                 FROM remote_albums ra JOIN artists a ON a.id = ra.artist_id WHERE ra.id = ?1",
                [&id],
                |r| {
                    let sources: String = r.get(9)?;
                    Ok(DiscoEntry {
                        title: r.get(0)?,
                        artist: r.get(1)?,
                        album_type: r.get(2)?,
                        release_date: r.get(3)?,
                        year: r.get(4)?,
                        mb_release_group_id: r.get(5)?,
                        cover_url: r.get(6)?,
                        track_count: r.get(7)?,
                        library_album_id: r.get(8)?,
                        sources: serde_json::from_str(&sources).unwrap_or_default(),
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::not_found("discography entry"))
        })
        .await?;

    let integ = s.integrations.get(&s.settings);
    let sources = integ.sources.clone();
    let enabled = sources.enabled();
    let priority = sources.priority();
    let rank = |p: RemoteProvider| priority.iter().position(|x| *x == p).unwrap_or(priority.len());
    let mut candidates: Vec<&DiscographySource> = e
        .sources
        .iter()
        .filter(|src| {
            enabled.contains(&src.provider) && req.provider.is_none_or(|p| p == src.provider) && req.source_id.as_ref().is_none_or(|id| *id == src.id)
        })
        .collect();
    candidates.sort_by(|a, b| b.confidence.total_cmp(&a.confidence).then(rank(a.provider).cmp(&rank(b.provider))));
    let chosen: (RemoteProvider, String) = match (candidates.first(), req.provider, &req.source_id) {
        (Some(src), _, _) => (src.provider, src.id.clone()),
        // A source the user picked by hand (e.g. from a fresh search) that isn't stored.
        (None, Some(p), Some(id)) => (p, id.clone()),
        (None, _, _) => {
            // No stored source (or not on the requested provider): search now.
            ctx.progress(0.01, "Looking for a source").await;
            let q = AlbumQuery { title: e.title.clone(), artist: e.artist.clone(), year: e.year, track_count: e.track_count };
            let providers: Vec<RemoteProvider> = req.provider.into_iter().collect();
            let found = resolve_album(&sources, &q, &providers, 3).await.unwrap_or_default();
            let best = found
                .into_iter()
                .find(|r| r.score >= CONFIDENT)
                .ok_or_else(|| Error::not_found(format!("no confident source found for “{}” by {}", e.title, e.artist)))?;
            (best.album.provider, best.album.id)
        }
    };

    let album = AlbumContext {
        title: Some(e.title.clone()),
        artist: Some(e.artist.clone()),
        release_date: e.release_date.clone().or_else(|| e.year.map(|y| y.to_string())),
        album_type: e.album_type.as_deref().map(crate::library::summary::parse_album_type),
        mb_release_group_id: e.mb_release_group_id.clone(),
        target_album_id: e.library_album_id.clone(),
        cover_url: e.cover_url.clone(),
    };
    let acq = AcquireRequest { provider: chosen.0, kind: AcquireKind::Album, id: chosen.1, target_album_id: e.library_album_id.clone() };
    let res = run_item(&ctx, &acq, album, vec![]).await?;

    if let Some(album_id) = res.album_ids.first().cloned() {
        let entry = req.entry_id.clone();
        s.db.write(move |tx| {
            tx.execute("UPDATE remote_albums SET library_album_id = ?2 WHERE id = ?1", params![entry, album_id])?;
            Ok(())
        })
        .await?;
    }
    Ok(Some(serde_json::to_value(res)?))
}

async fn job_bandcamp_collection(ctx: JobCtx) -> Result<Option<Value>> {
    let s = ctx.state.clone();
    let sources = s.integrations.get(&s.settings).sources.clone();
    ctx.progress(0.05, "Reading your Bandcamp collection").await;
    let purchases = sources.bandcamp().purchases().await?;
    let total = purchases.len();
    let keys: Vec<(String, Option<String>)> = purchases.iter().map(|p| (p.id.clone(), p.url.clone())).collect();
    let owned: Vec<bool> = s
        .db
        .read(move |c| {
            let mut st = c.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM external_links WHERE provider = 'bandcamp' AND (external_id = ?1 OR (?2 IS NOT NULL AND (external_id = ?2 OR url = ?2))))
                     OR EXISTS(SELECT 1 FROM sources WHERE provider = 'bandcamp' AND kind = 'file' AND (external_id = ?1 OR (?2 IS NOT NULL AND (external_url = ?2 OR original_path = ?2))))",
            )?;
            keys.iter().map(|(id, url)| Ok(st.query_row(params![id, url], |r| r.get::<_, bool>(0))?)).collect()
        })
        .await?;
    let mut queued = 0;
    let mut skipped = 0;
    for (i, (p, have)) in purchases.iter().zip(owned).enumerate() {
        ctx.check()?;
        if have {
            skipped += 1;
            continue;
        }
        let kind = if p.item_type.starts_with("track") { AcquireKind::Track } else { AcquireKind::Album };
        let req = AcquireRequest { provider: RemoteProvider::Bandcamp, kind, id: p.url.clone().unwrap_or_else(|| p.id.clone()), target_album_id: None };
        match enqueue(&s, req, Some(&ctx.id)).await {
            Ok(_) => queued += 1,
            Err(e) => tracing::warn!(error = %e, item = %p.title, "could not queue Bandcamp item"),
        }
        if i % 10 == 0 {
            ctx.progress(0.05 + 0.9 * i as f32 / total.max(1) as f32, format!("Queued {queued} of {total}")).await;
        }
    }
    s.events.notify("info", format!("Bandcamp collection: {queued} downloads queued, {skipped} already in the library"));
    Ok(Some(serde_json::json!({ "total": total, "queued": queued, "already_in_library": skipped })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_titles() {
        assert_eq!(split_video_title("Slowdive - Alison (Official Video)", None), (Some("Slowdive".into()), "Alison".into()));
        assert_eq!(split_video_title("宇多田ヒカル – First Love [Official Audio]", None), (Some("宇多田ヒカル".into()), "First Love".into()));
        assert_eq!(split_video_title("Alison", Some("Slowdive - Topic")), (Some("Slowdive".into()), "Alison".into()));
        assert_eq!(split_video_title("Кино - Группа крови (HD)", None), (Some("Кино".into()), "Группа крови".into()));
    }

    #[test]
    fn single_video_becomes_single() {
        let info = YtInfo { id: "abc".into(), title: "Low - Lullaby (Official Audio)".into(), extractor: Some("Youtube".into()), ..Default::default() };
        let h = hints_for(&info, RemoteProvider::Youtube, AcquireKind::Track, &AlbumContext::default(), &[]);
        assert_eq!(h.title.as_deref(), Some("Lullaby"));
        assert_eq!(h.artist.as_deref(), Some("Low"));
        assert_eq!(h.album.as_deref(), Some("Lullaby"));
        assert_eq!(h.album_type, Some(AlbumType::Single));
        assert_eq!(h.provider.as_deref(), Some("youtube"));
        assert_eq!(h.external_id.as_deref(), Some("abc"));
    }

    #[test]
    fn spotify_resolved_download_is_stored_as_youtube() {
        let info = YtInfo { id: "v1".into(), title: "x".into(), track: Some("Song".into()), artist: Some("A".into()), extractor: Some("Youtube".into()), ..Default::default() };
        assert_eq!(provider_of(&info, RemoteProvider::Spotify), RemoteProvider::Youtube);
        let info = YtInfo { extractor: None, ..info };
        assert_eq!(provider_of(&info, RemoteProvider::Spotify), RemoteProvider::Youtube);
        assert_eq!(provider_of(&info, RemoteProvider::Bandcamp), RemoteProvider::Bandcamp);
    }

    #[test]
    fn album_context_wins() {
        let info = YtInfo { id: "t".into(), title: "x".into(), track: Some("T".into()), artist: Some("A".into()), album: Some("Wrong".into()), playlist_index: Some(4), ..Default::default() };
        let ctx = AlbumContext { title: Some("Right".into()), artist: Some("A".into()), target_album_id: Some("alb".into()), ..Default::default() };
        let h = hints_for(&info, RemoteProvider::Bandcamp, AcquireKind::Album, &ctx, &[]);
        assert_eq!(h.album.as_deref(), Some("Right"));
        assert_eq!(h.track_number, Some(4));
        assert_eq!(h.target_album_id.as_deref(), Some("alb"));
    }
}
