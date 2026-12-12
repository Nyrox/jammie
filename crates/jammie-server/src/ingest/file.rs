//! Importing one audio file: probe → (remux) → hash/dedupe → fingerprint + loudness → upload →
//! place → artwork → user data.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jammie_api::AlbumType;
use jammie_core::{Error, Result, ids, text, time};
use jammie_media::{DownloadFormat, MediaTools, Picture, PictureKind, Probe, TagSet};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::place::{self, NewSource, PlaceOptions, Placed, TrackMeta};
use crate::artwork::{self, StoredArt};
use crate::library::credits;
use crate::state::AppState;
use crate::storage::Storage;

/// An external id to record for the placed entities (`external_links`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExternalRef {
    /// `track` | `album` | `artist`
    pub entity: String,
    pub provider: String,
    pub external_id: String,
    pub url: Option<String>,
    /// For `artist`: which credited artist (matched by name among album/track artists);
    /// `None` = the album's main artist.
    pub name: Option<String>,
}

/// Metadata and context supplied by the importer (provider metadata, Jellyfin user data …).
/// Everything is optional; present values override what the file's tags say.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hints {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub album_artists: Vec<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub release_date: Option<String>,
    pub album_type: Option<AlbumType>,
    pub compilation: Option<bool>,
    pub genres: Vec<String>,
    /// Source label for `genres` (defaults to `provider`).
    pub genre_source: Option<String>,
    pub isrc: Option<String>,
    pub mb_recording_id: Option<String>,
    pub mb_release_id: Option<String>,
    pub mb_release_group_id: Option<String>,
    pub mb_artist_ids: Vec<String>,
    pub mb_album_artist_ids: Vec<String>,
    pub label: Option<String>,
    pub lyrics: Option<String>,
    pub comment: Option<String>,
    /// Cover to use when neither the file nor its folder has one.
    pub cover_url: Option<String>,
    /// Provenance recorded for a `cover_url` cover. Default `thumbnail`, which lets Cover Art
    /// Archive art replace it later; set a non-replaceable origin only for curated art.
    pub cover_origin: Option<String>,

    /// Source identity (`youtube`, `bandcamp`, `jellyfin`, …); defaults to the import origin.
    pub provider: Option<String>,
    pub external_id: Option<String>,
    pub external_url: Option<String>,
    /// Put the track on this album.
    pub target_album_id: Option<String>,
    /// Path relative to the import root (`Artist/Album/01 Title.flac`): drives tag fallbacks.
    pub relative_path: Option<String>,
    /// Stored as the source's original path (defaults to `relative_path`, then the file path).
    pub original_path: Option<String>,
    pub links: Vec<ExternalRef>,

    // Jellyfin user data (applied idempotently, also to duplicates).
    pub play_count: Option<i64>,
    /// Unix ms.
    pub last_played: Option<i64>,
    pub favorite: bool,
    /// 0..10
    pub rating: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileError {
    pub path: String,
    pub error: String,
}

/// Summary of an import batch (job result).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportReport {
    pub total: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub failed: usize,
    /// Non-audio files that were not imported (artwork, logs, cue sheets …).
    pub skipped: usize,
    pub new_albums: usize,
    pub new_tracks: usize,
    pub album_ids: Vec<String>,
    pub errors: Vec<FileError>,
}

impl ImportReport {
    pub fn record(&mut self, path: &str, res: &Result<Placed>) {
        self.total += 1;
        match res {
            Ok(p) => {
                if p.duplicate {
                    self.duplicates += 1;
                } else {
                    self.imported += 1;
                }
                self.new_albums += p.new_album as usize;
                self.new_tracks += p.new_track as usize;
                if !self.album_ids.contains(&p.album_id) && self.album_ids.len() < 500 {
                    self.album_ids.push(p.album_id.clone());
                }
            }
            Err(e) => {
                self.failed += 1;
                if self.errors.len() < 1000 {
                    self.errors.push(FileError { path: path.to_string(), error: e.to_string() });
                }
            }
        }
    }

    pub fn summary(&self) -> String {
        let mut s = format!("{} imported", self.imported);
        if self.duplicates > 0 {
            s.push_str(&format!(", {} already in library", self.duplicates));
        }
        if self.failed > 0 {
            s.push_str(&format!(", {} failed", self.failed));
        }
        s
    }
}

/// Shared state of a batch import. `import` may be called concurrently.
pub struct ImportSession {
    state: AppState,
    origin: String,
    batch: String,
    new_albums: Mutex<Vec<String>>,
    /// Every album this session placed a track on, including tracks that were already in the
    /// library (see [`ImportSession::touch`]).
    touched: Mutex<HashSet<String>>,
    /// Albums known to have a cover.
    covered: Mutex<HashSet<String>>,
    /// Best cover image found next to audio files, per directory.
    dir_covers: tokio::sync::Mutex<HashMap<PathBuf, Option<StoredArt>>>,
    /// Skip Chromaprint/EBU R128 analysis (tests, quick re-imports).
    pub analyse: bool,
}

impl ImportSession {
    pub fn new(state: &AppState, origin: &str, batch: &str) -> Self {
        ImportSession {
            state: state.clone(),
            origin: origin.to_string(),
            batch: batch.to_string(),
            new_albums: Mutex::new(Vec::new()),
            touched: Mutex::new(HashSet::new()),
            covered: Mutex::new(HashSet::new()),
            dir_covers: tokio::sync::Mutex::new(HashMap::new()),
            analyse: true,
        }
    }

    #[allow(dead_code)]
    pub fn batch(&self) -> &str {
        &self.batch
    }

    pub fn new_albums(&self) -> Vec<String> {
        self.new_albums.lock().unwrap().clone()
    }

    /// Record that a track of `album_id` is part of this import even though it was not placed by
    /// [`ImportSession::import`] (e.g. a Jellyfin item already imported by an earlier run).
    pub fn touch(&self, album_id: &str) {
        self.touched.lock().unwrap().insert(album_id.to_string());
    }

    /// Schedule metadata enrichment once per album created in this session — after all of its
    /// tracks are in, because identification matches the whole tracklist.
    ///
    /// Also covers albums this session only added to (or found complete) that were never
    /// enriched: an import interrupted mid-album (pod restart, crash) created the album but died
    /// before reaching this point, and the resumed run sees it as existing, not new. Albums that
    /// were enriched before (matched, unmatched, review, manual) are left alone so re-running an
    /// import doesn't re-identify the whole library.
    pub async fn finish(self) -> Vec<String> {
        let albums = self.new_albums();
        let others: Vec<String> = {
            let touched = self.touched.lock().unwrap();
            touched.iter().filter(|a| !albums.contains(a)).cloned().collect()
        };
        let mut pending = Vec::new();
        for chunk in others.chunks(500) {
            let ids = chunk.to_vec();
            let found = self
                .state
                .db
                .read(move |c| {
                    let mut p = jammie_core::db::util::Params::new();
                    let list = p.push_list(ids);
                    let mut st = c.prepare(&format!("SELECT id FROM albums WHERE metadata_state = 'pending' AND id IN ({list})"))?;
                    let rows = st.query_map(&p.as_params()[..], |r| r.get::<_, String>(0))?;
                    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
                })
                .await;
            match found {
                Ok(f) => pending.extend(f),
                Err(e) => tracing::warn!(error = %e, "could not look up albums pending enrichment"),
            }
        }
        for a in albums.iter().chain(&pending) {
            crate::enrich::schedule_album(&self.state, a, false).await;
        }
        albums
    }

    /// Import one file. The file itself is left in place (callers clean their staging).
    pub async fn import(&self, path: &Path, hints: Option<&Hints>) -> Result<Placed> {
        let s = &self.state;
        let default_hints = Hints::default();
        let h = hints.unwrap_or(&default_hints);
        let meta_fs = tokio::fs::metadata(path).await.map_err(|e| Error::invalid(format!("cannot read file: {e}")))?;
        if !meta_fs.is_file() {
            return Err(Error::invalid("not a file"));
        }
        if meta_fs.len() == 0 {
            return Err(Error::invalid("empty file"));
        }

        let first = s.media.probe(path).await.map_err(|e| Error::invalid(format!("not a readable audio file: {e}")))?;
        let tags = first.tags.clone();
        let pictures = first.pictures.clone();

        // WebM/Matroska/ADTS are remuxed into a taggable container; tags are carried over.
        let mut tmp_dir: Option<PathBuf> = None;
        let (probe, file): (Probe, PathBuf) = if MediaTools::needs_normalising(&first.container) {
            let dir = s.cache.temp_dir()?;
            tmp_dir = Some(dir.clone());
            let ext = MediaTools::download_extension(&first.codec, DownloadFormat::Best);
            let out = dir.join(format!("audio.{ext}"));
            let res = async {
                s.media.convert_download(path, &out, &first.codec, DownloadFormat::Best).await?;
                let front = best_picture(&pictures).cloned();
                let (o, t) = (out.clone(), tags.clone());
                let tagged = tokio::task::spawn_blocking(move || jammie_media::write_tags(&o, &t, front.as_ref()))
                    .await
                    .map_err(|e| Error::other(e.to_string()))?;
                if let Err(e) = tagged {
                    tracing::debug!(error = %e, "could not tag remuxed file");
                }
                let p = s.media.probe(&out).await?;
                Ok::<_, Error>((p, out.clone()))
            }
            .await;
            match res {
                Ok(v) => v,
                Err(e) => {
                    let _ = tokio::fs::remove_dir_all(&dir).await;
                    return Err(e);
                }
            }
        } else {
            (first, path.to_path_buf())
        };

        let res = self.import_analysed(path, &file, probe, tags, &pictures, h).await;
        if let Some(d) = tmp_dir {
            let _ = tokio::fs::remove_dir_all(d).await;
        }
        res
    }

    async fn import_analysed(
        &self,
        orig_path: &Path,
        file: &Path,
        probe: Probe,
        tags: TagSet,
        pictures: &[Picture],
        h: &Hints,
    ) -> Result<Placed> {
        let s = &self.state;
        let provider = h.provider.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| self.origin.clone());
        let (hash, size) = jammie_media::sha256_file(file).await?;

        // Cheap dedupe before any expensive work or upload.
        let pre = {
            let (hash, provider, ext) = (hash.clone(), provider.clone(), h.external_id.clone());
            s.db.read(move |c| existing_source(c, &hash, &provider, ext.as_deref())).await?
        };
        if let Some(placed) = pre {
            let (p2, hh) = (placed.clone(), h.clone());
            let origin = self.origin.clone();
            s.db.write(move |tx| apply_extras(tx, &p2, &hh, &origin)).await?;
            self.ensure_cover(&placed.album_id, orig_path, pictures, h).await;
            return Ok(placed);
        }

        // Analysis (both optional).
        let duration = probe.duration_ms;
        let (fp, loud) = if self.analyse {
            tokio::join!(s.media.fingerprint(file, duration), s.media.loudness(file))
        } else {
            (Err(Error::other("skipped")), Err(Error::other("skipped")))
        };
        let fingerprint = match fp {
            Ok(f) => Some(f.to_storage()),
            Err(e) => {
                if self.analyse {
                    tracing::debug!(path = %orig_path.display(), error = %e, "fingerprint failed");
                }
                None
            }
        };
        let (lufs, gain, peak) = match loud {
            Ok(l) => (Some(l.integrated_lufs as f64), Some(l.gain_db as f64), Some(l.peak as f64)),
            Err(e) => {
                if self.analyse {
                    tracing::debug!(path = %orig_path.display(), error = %e, "loudness analysis failed");
                }
                // ReplayGain 2.0 targets -18 LUFS, same reference as ours.
                let g = tags.replaygain_track_gain.map(|g| g as f64);
                (g.map(|g| -18.0 - g), g, tags.replaygain_track_peak.map(|p| p as f64))
            }
        };

        let quality =
            jammie_media::quality_score(&probe.codec, probe.lossless, probe.bitrate, probe.sample_rate, probe.bit_depth);
        let ext = if probe.extension.is_empty() {
            file.extension().and_then(|e| e.to_str()).unwrap_or("bin").to_ascii_lowercase()
        } else {
            probe.extension.clone()
        };
        let key = Storage::audio_key(&hash, &ext);
        let uploaded = if s.storage.exists(&key).await? {
            false
        } else {
            s.storage.put_file(&key, file).await?;
            true
        };

        // Metadata.
        let rel = h.relative_path.clone();
        let hint_path = rel.as_deref().map(Path::new).unwrap_or(orig_path);
        let mut meta = place::meta_from_tags(&tags, probe.duration_ms, Some(hint_path));
        let file_genres = apply_hints(&mut meta, &tags, h, &provider);
        let original_path = h
            .original_path
            .clone()
            .or(rel)
            .unwrap_or_else(|| orig_path.to_string_lossy().to_string());
        let src = NewSource {
            kind: "file".into(),
            provider,
            external_id: h.external_id.clone(),
            external_url: h.external_url.clone(),
            object_hash: Some(hash.clone()),
            object_key: Some(key.clone()),
            size_bytes: Some(size as i64),
            container: Some(probe.container.clone()),
            codec: Some(probe.codec.clone()),
            bitrate: probe.bitrate,
            sample_rate: probe.sample_rate,
            bit_depth: probe.bit_depth,
            channels: probe.channels,
            lossless: probe.lossless,
            duration_ms: probe.duration_ms,
            fingerprint,
            acoustid: tags.acoustid_id.clone().filter(|a| ids::looks_like_mbid(a)),
            loudness_lufs: lufs,
            track_gain_db: gain,
            track_peak: peak,
            original_tags: serde_json::to_string(&tags).ok(),
            original_path: Some(original_path),
            quality_score: quality,
            import_batch: Some(self.batch.clone()).filter(|b| !b.is_empty()),
        };
        let opts = PlaceOptions { target_album_id: h.target_album_id.clone(), origin: self.origin.clone() };
        let hh = h.clone();
        let origin = self.origin.clone();
        let placed = s
            .db
            .write(move |tx| {
                let p = place::place(tx, &meta, &src, &opts)?;
                if let Some(g) = &file_genres {
                    place::add_album_genres(tx, &p.album_id, "file", g)?;
                }
                apply_extras(tx, &p, &hh, &origin)?;
                Ok(p)
            })
            .await;
        let placed = match placed {
            Ok(p) => p,
            Err(e) => {
                if uploaded {
                    let hash = hash.clone();
                    let referenced = s
                        .db
                        .read(move |c| Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM sources WHERE object_hash = ?1)", [&hash], |r| r.get::<_, bool>(0))?))
                        .await
                        .unwrap_or(true);
                    if !referenced {
                        let _ = s.storage.delete(&key).await;
                    }
                }
                return Err(e);
            }
        };
        if placed.duplicate && uploaded {
            // Raced with a concurrent import of the same file; the object is shared, keep it.
        }
        if placed.new_album {
            let mut na = self.new_albums.lock().unwrap();
            if !na.contains(&placed.album_id) {
                na.push(placed.album_id.clone());
            }
        }
        self.touch(&placed.album_id);
        self.ensure_cover(&placed.album_id, orig_path, pictures, h).await;
        Ok(placed)
    }

    /// Give the album a cover if it has none: embedded art → folder image → hint URL.
    async fn ensure_cover(&self, album_id: &str, orig_path: &Path, pictures: &[Picture], h: &Hints) {
        if self.covered.lock().unwrap().contains(album_id) {
            return;
        }
        let s = &self.state;
        let id = album_id.to_string();
        let has: bool = s
            .db
            .read(move |c| Ok(c.query_row("SELECT cover_hash IS NOT NULL FROM albums WHERE id = ?1", [&id], |r| r.get(0)).optional()?.unwrap_or(true)))
            .await
            .unwrap_or(true);
        if has {
            self.covered.lock().unwrap().insert(album_id.to_string());
            return;
        }
        // (art, provenance): file art is authoritative; URL covers default to a replaceable
        // origin so Cover Art Archive images can supersede provider thumbnails.
        let mut art: Option<(StoredArt, String)> = None;
        if let Some(p) = best_picture(pictures) {
            match artwork::store(s, p.data.clone()).await {
                Ok(a) => art = Some((a, "embedded".into())),
                Err(e) => tracing::debug!(error = %e, "embedded artwork rejected"),
            }
        }
        if art.is_none() {
            if let Some(dir) = orig_path.parent() {
                art = self.dir_cover(dir).await.map(|a| (a, "folder".into()));
            }
        }
        if art.is_none() {
            if let Some(url) = h.cover_url.as_deref().filter(|u| !u.is_empty()) {
                match artwork::store_url(s, url).await {
                    Ok(a) => {
                        let origin = h.cover_origin.clone().filter(|o| !o.is_empty()).unwrap_or_else(|| THUMBNAIL_ORIGIN.into());
                        art = Some((a, origin));
                    }
                    Err(e) => tracing::debug!(error = %e, url, "cover download failed"),
                }
            }
        }
        let Some((art, origin)) = art else { return };
        let id = album_id.to_string();
        let res = s
            .db
            .write(move |tx| {
                let none: bool = tx
                    .query_row("SELECT cover_hash IS NULL FROM albums WHERE id = ?1", [&id], |r| r.get(0))
                    .optional()?
                    .unwrap_or(false);
                if none { artwork::set_album_cover(tx, &id, &art, &origin, false) } else { Ok(true) }
            })
            .await;
        if let Ok(true) = res {
            self.covered.lock().unwrap().insert(album_id.to_string());
        }
    }

    /// Best cover image in a directory (or its parent for `CD1`-style folders), cached.
    async fn dir_cover(&self, dir: &Path) -> Option<StoredArt> {
        let mut cache = self.dir_covers.lock().await;
        if let Some(v) = cache.get(dir) {
            return v.clone();
        }
        let mut found = None;
        let mut candidates = image_files(dir).await;
        let is_disc_dir = dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| place::parse_disc_dir(n).is_some());
        if is_disc_dir {
            if let Some(parent) = dir.parent() {
                candidates.extend(image_files(parent).await);
            }
        }
        candidates.sort_by_key(|p| jammie_media::cover_file_rank(p));
        for c in candidates.into_iter().filter(|p| jammie_media::cover_file_rank(p) < 9).take(3) {
            let Ok(bytes) = tokio::fs::read(&c).await else { continue };
            match artwork::store(&self.state, bytes).await {
                Ok(a) => {
                    found = Some(a);
                    break;
                }
                Err(e) => tracing::debug!(path = %c.display(), error = %e, "folder image rejected"),
            }
        }
        cache.insert(dir.to_path_buf(), found.clone());
        found
    }
}

async fn image_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else { return out };
    while let Ok(Some(e)) = rd.next_entry().await {
        let p = e.path();
        if jammie_media::is_cover_file(&p)
            && e.metadata().await.is_ok_and(|m| m.is_file() && m.len() as usize <= artwork::MAX_ART_BYTES && m.len() > 0)
        {
            out.push(p);
        }
    }
    out
}

fn best_picture(pictures: &[Picture]) -> Option<&Picture> {
    pictures
        .iter()
        .find(|p| matches!(p.kind, PictureKind::Front))
        .or_else(|| pictures.iter().find(|p| matches!(p.kind, PictureKind::Other)))
        .filter(|p| !p.data.is_empty())
}

/// Import a single file (its own session: enrichment is scheduled for a new album).
#[allow(dead_code)]
pub async fn import_file(state: &AppState, path: &Path, hints: Option<&Hints>, origin: &str, batch: &str) -> Result<Placed> {
    let session = ImportSession::new(state, origin, batch);
    let res = session.import(path, hints).await;
    session.finish().await;
    res
}

/// Provenance for covers that came from a URL hint (provider thumbnails): Cover Art Archive
/// art may replace covers with this origin.
pub const THUMBNAIL_ORIGIN: &str = "thumbnail";

/// Cover origins that automatic Cover Art Archive covers may replace.
pub const REPLACEABLE_COVER_ORIGINS: &[&str] = &["youtube", "soundcloud", "spotify", "deezer", THUMBNAIL_ORIGIN];

/// The provider's name when it is a replaceable cover origin, else `thumbnail`.
pub fn replaceable_cover_origin(provider: &str) -> String {
    if REPLACEABLE_COVER_ORIGINS.contains(&provider) { provider.to_string() } else { THUMBNAIL_ORIGIN.to_string() }
}

/// Add a stream-only (remote) source: place it, record `links`, give the album the provider's
/// cover when it has none (recorded with a replaceable origin), and schedule enrichment for a
/// new album.
#[allow(dead_code)]
pub async fn place_remote(
    state: &AppState,
    meta: TrackMeta,
    mut src: NewSource,
    opts: PlaceOptions,
    cover_url: Option<String>,
    links: Vec<ExternalRef>,
) -> Result<Placed> {
    src.kind = "remote".into();
    if src.external_id.as_deref().is_none_or(str::is_empty) {
        return Err(Error::invalid("remote sources need a provider id"));
    }
    let origin = if opts.origin.is_empty() { src.provider.clone() } else { opts.origin.clone() };
    let hints = Hints { links, ..Default::default() };
    let o2 = origin.clone();
    let placed = state
        .db
        .write(move |tx| {
            let p = place::place(tx, &meta, &src, &opts)?;
            apply_extras(tx, &p, &hints, &o2)?;
            Ok(p)
        })
        .await?;
    if let Some(url) = cover_url.filter(|u| !u.is_empty()) {
        let id = placed.album_id.clone();
        let missing: bool = state
            .db
            .read(move |c| Ok(c.query_row("SELECT cover_hash IS NULL FROM albums WHERE id = ?1", [&id], |r| r.get(0)).optional()?.unwrap_or(false)))
            .await?;
        if missing {
            match artwork::store_url(state, &url).await {
                Ok(art) => {
                    let id = placed.album_id.clone();
                    let origin = replaceable_cover_origin(&origin);
                    state
                        .db
                        .write(move |tx| {
                            let none: bool = tx.query_row("SELECT cover_hash IS NULL FROM albums WHERE id = ?1", [&id], |r| r.get(0))?;
                            if none {
                                artwork::set_album_cover(tx, &id, &art, &origin, false)?;
                            }
                            Ok(())
                        })
                        .await?;
                }
                Err(e) => tracing::debug!(error = %e, %url, "remote cover download failed"),
            }
        }
    }
    if placed.new_album {
        crate::enrich::schedule_album(state, &placed.album_id, false).await;
    }
    Ok(placed)
}

/// Already-known source for this content hash or provider id (files only).
fn existing_source(c: &Connection, hash: &str, provider: &str, external_id: Option<&str>) -> Result<Option<Placed>> {
    let row: Option<(String, String, String)> = c
        .query_row(
            "SELECT s.id, s.track_id, t.album_id FROM sources s JOIN tracks t ON t.id = s.track_id WHERE s.object_hash = ?1",
            [hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let row = match (row, external_id.filter(|e| !e.is_empty())) {
        (Some(r), _) => Some(r),
        (None, Some(ext)) => c
            .query_row(
                "SELECT s.id, s.track_id, t.album_id FROM sources s JOIN tracks t ON t.id = s.track_id
                 WHERE s.provider = ?1 AND s.external_id = ?2 AND s.kind = 'file' LIMIT 1",
                params![provider, ext],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?,
        (None, None) => None,
    };
    Ok(row.map(|(sid, tid, aid)| Placed { album_id: aid, track_id: tid, source_id: Some(sid), duplicate: true, ..Default::default() }))
}

/// Apply hints over tag metadata. Returns the file's own genres when the hints replaced them
/// (so they can still be recorded under the `file` source).
fn apply_hints(meta: &mut TrackMeta, tags: &TagSet, h: &Hints, provider: &str) -> Option<Vec<String>> {
    let ne = |v: &Option<String>| v.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(t) = ne(&h.title) {
        meta.title = t;
    }
    let artists_hinted = ne(&h.artist).is_some() || !h.artists.is_empty();
    if artists_hinted {
        let display = ne(&h.artist);
        meta.artists = credits::credits_from_tags(display.as_deref(), &h.artists, &h.mb_artist_ids);
    }
    if let Some(a) = ne(&h.album) {
        meta.album = a;
        if meta.album_type == Some(AlbumType::Single) && tags.album.is_none() {
            meta.album_type = None;
        }
    }
    let album_artist = ne(&h.album_artist);
    if album_artist.is_some() || !h.album_artists.is_empty() {
        meta.album_artists = credits::credits_from_tags(album_artist.as_deref(), &h.album_artists, &h.mb_album_artist_ids);
        if meta.album_artists.iter().any(|c| place::is_various_name(&c.name)) {
            meta.compilation = true;
            meta.album_artists = vec![place::various_artists_credit()];
        } else if h.compilation != Some(true) {
            meta.compilation = false;
        }
    } else if artists_hinted && tags.album_artist.is_none() && tags.album_artists.is_empty() && !meta.compilation {
        meta.album_artists = meta.artists.iter().filter(|c| !c.featured).cloned().collect();
    }
    if let Some(c) = h.compilation {
        meta.compilation = c;
        if c {
            meta.album_artists = vec![place::various_artists_credit()];
        }
    }
    if let Some(n) = h.track_number.filter(|n| *n > 0) {
        meta.track_number = Some(n);
    }
    if let Some(d) = h.disc_number.filter(|d| *d > 0) {
        meta.disc_number = d;
    }
    if let Some(d) = h.release_date.as_deref().and_then(place::norm_date) {
        meta.year = time::year_of(&d);
        meta.release_date = Some(d);
    }
    if let Some(t) = h.album_type {
        meta.album_type = Some(t);
    } else if meta.compilation && meta.album_type.is_none() {
        meta.album_type = Some(AlbumType::Compilation);
    }
    if let Some(v) = ne(&h.isrc) {
        let v: String = v.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
        if v.len() == 12 {
            meta.isrc = Some(v);
        }
    }
    let mbid = |v: &Option<String>| ne(v).map(|s| s.to_ascii_lowercase()).filter(|s| ids::looks_like_mbid(s));
    if let Some(v) = mbid(&h.mb_recording_id) {
        meta.mb_recording_id = Some(v);
    }
    if let Some(v) = mbid(&h.mb_release_id) {
        meta.mb_release_id = Some(v);
    }
    if let Some(v) = mbid(&h.mb_release_group_id) {
        meta.mb_release_group_id = Some(v);
    }
    if let Some(v) = ne(&h.label) {
        meta.label = Some(v);
    }
    if let Some(v) = ne(&h.lyrics) {
        meta.lyrics = Some(v);
    }
    if let Some(v) = ne(&h.comment) {
        meta.comment = Some(v);
    }
    if !h.genres.is_empty() {
        let file = std::mem::replace(&mut meta.genres, h.genres.clone());
        meta.genre_source = h.genre_source.clone().filter(|g| !g.is_empty()).unwrap_or_else(|| provider.to_string());
        if meta.genre_source != "file" && !file.is_empty() {
            return Some(file);
        }
    }
    None
}

/// Jellyfin user data and external links; idempotent (safe for duplicates and re-runs).
pub(crate) fn apply_extras(tx: &Connection, p: &Placed, h: &Hints, origin: &str) -> Result<()> {
    let now = time::now_ms();
    if h.play_count.is_some_and(|n| n > 0) || h.last_played.is_some() {
        tx.execute(
            "INSERT INTO track_stats (track_id, imported_plays, last_played_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(track_id) DO UPDATE SET
               imported_plays = MAX(imported_plays, excluded.imported_plays),
               last_played_at = COALESCE(MAX(last_played_at, excluded.last_played_at), last_played_at, excluded.last_played_at)",
            params![p.track_id, h.play_count.unwrap_or(0).max(0), h.last_played],
        )?;
    }
    if h.favorite {
        tx.execute(
            "UPDATE tracks SET loved_at = ?1, updated_at = ?2 WHERE id = ?3 AND loved_at IS NULL",
            params![h.last_played.unwrap_or(now), now, p.track_id],
        )?;
    }
    if let Some(r) = h.rating.filter(|r| (0..=10).contains(r)) {
        tx.execute("UPDATE tracks SET rating = ?1, updated_at = ?2 WHERE id = ?3 AND rating IS NULL", params![r, now, p.track_id])?;
    }
    for l in &h.links {
        if l.external_id.is_empty() || l.provider.is_empty() {
            continue;
        }
        let entity_ids: Vec<(String, String)> = match l.entity.as_str() {
            "track" => vec![("track".into(), p.track_id.clone())],
            "album" => vec![("album".into(), p.album_id.clone())],
            "artist" => linked_artist(tx, p, l.name.as_deref())?.into_iter().map(|a| ("artist".to_string(), a)).collect(),
            _ => vec![],
        };
        for (et, id) in entity_ids {
            tx.execute(
                "INSERT OR IGNORE INTO external_links (entity_type, entity_id, provider, external_id, url, confidence, verified, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1.0, 1, ?6)",
                params![et, id, l.provider, l.external_id, l.url, now],
            )?;
        }
    }
    let _ = origin;
    Ok(())
}

fn linked_artist(c: &Connection, p: &Placed, name: Option<&str>) -> Result<Option<String>> {
    match name {
        Some(n) => {
            let key = text::match_key(n);
            Ok(c.query_row(
                "SELECT ar.id FROM artists ar WHERE ar.name_fold = ?1 AND (
                    ar.id IN (SELECT artist_id FROM album_artists WHERE album_id = ?2)
                    OR ar.id IN (SELECT artist_id FROM track_artists WHERE track_id = ?3))
                 LIMIT 1",
                params![key, p.album_id, p.track_id],
                |r| r.get(0),
            )
            .optional()?)
        }
        None => Ok(c
            .query_row(
                "SELECT artist_id FROM album_artists WHERE album_id = ?1 AND role = 'main' ORDER BY position LIMIT 1",
                [&p.album_id],
                |r| r.get(0),
            )
            .optional()?),
    }
}
