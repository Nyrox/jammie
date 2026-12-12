//! `export.folder`: write albums as `Artist/Album (Year)/NN Title.ext` (+ cover, optional tags)
//! to a server directory. Also the library → tags mapping shared with zip downloads.

use std::path::{Path, PathBuf};

use jammie_api::ExportRequest;
use jammie_core::{Error, Result};
use jammie_media::{Picture, PictureKind, TagSet};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::paths;
use crate::diskcache::Area;
use crate::jobs::JobCtx;
use crate::state::AppState;
use crate::storage::Storage;
use crate::util::safe_component;

pub const KIND_EXPORT: &str = "export.folder";

/// One exportable track (its best stored file).
#[derive(Debug, Clone)]
pub struct ExportTrack {
    #[allow(dead_code)]
    pub track_id: String,
    pub disc: i32,
    pub number: Option<i32>,
    pub title: String,
    pub object_key: String,
    pub object_hash: String,
    pub ext: String,
    pub size: i64,
    pub tags: TagSet,
}

#[derive(Debug, Clone)]
pub struct ExportAlbum {
    pub id: String,
    pub title: String,
    pub artist_credit: String,
    pub year: Option<i32>,
    pub cover_hash: Option<String>,
    pub discs: i32,
    pub tracks: Vec<ExportTrack>,
}

impl ExportAlbum {
    /// `Artist/Album (Year)` — safe components, non-ASCII preserved.
    pub fn dir(&self) -> PathBuf {
        let album = match self.year {
            Some(y) => format!("{} ({y})", self.title),
            None => self.title.clone(),
        };
        PathBuf::from(safe_component(&self.artist_credit)).join(safe_component(&album))
    }

    /// `NN Title.ext` (`D-NN Title.ext` on multi-disc albums).
    pub fn file_name(&self, t: &ExportTrack) -> String {
        let num = t.number.map(|n| format!("{n:02} ")).unwrap_or_default();
        let disc = if self.discs > 1 { format!("{}-", t.disc) } else { String::new() };
        let prefix = if num.is_empty() && disc.is_empty() { String::new() } else { format!("{disc}{num}") };
        safe_component(&format!("{prefix}{}.{}", t.title, t.ext))
    }
}

/// Library metadata of a track as file tags.
pub fn track_tags(c: &Connection, track_id: &str) -> Result<TagSet> {
    type Row = (
        String,
        String,
        i32,
        Option<String>,
        Option<i32>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<f64>,
        Option<String>,
        String,
    );
    let (title, artist, disc, disc_title, number, isrc, rec, mbtrack, lyrics, bpm, key, album_id): Row = c
        .query_row(
            "SELECT title, artist_credit, disc_number, disc_title, track_number, isrc, mb_recording_id, mb_track_id, lyrics, bpm,
                    musical_key, album_id FROM tracks WHERE id = ?1",
            [track_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| Error::not_found("track"))?;
    type ARow = (String, String, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);
    let (album, album_artist, album_type, date, label, catno, country, rg, rel, comment): ARow = c.query_row(
        "SELECT title, artist_credit, album_type, release_date, label, catalog_number, country, mb_release_group_id, mb_release_id, comment
         FROM albums WHERE id = ?1",
        [&album_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
    )?;
    let names = |table: &str, key: &str, id: &str| -> Result<(Vec<String>, Vec<String>)> {
        let mut st = c.prepare_cached(&format!(
            "SELECT ar.name, ar.mbid FROM {table} x JOIN artists ar ON ar.id = x.artist_id WHERE x.{key} = ?1 AND x.role = 'main' ORDER BY x.position"
        ))?;
        let rows: Vec<(String, Option<String>)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let mbids = if rows.iter().all(|(_, m)| m.is_some()) { rows.iter().filter_map(|(_, m)| m.clone()).collect() } else { vec![] };
        Ok((rows.into_iter().map(|(n, _)| n).collect(), mbids))
    };
    let (artists, artist_mbids) = names("track_artists", "track_id", track_id)?;
    let (album_artists, album_artist_mbids) = names("album_artists", "album_id", &album_id)?;
    let mut st = c.prepare_cached(
        "SELECT g.name FROM effective_genres e JOIN genres g ON g.id = e.genre_id
         WHERE e.entity_type = 'album' AND e.entity_id = ?1 ORDER BY e.weight DESC, g.name LIMIT 5",
    )?;
    let genres: Vec<String> = st.query_map([&album_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let track_total: Option<i32> = c
        .query_row("SELECT MAX(track_number) FROM tracks WHERE album_id = ?1 AND disc_number = ?2", rusqlite::params![album_id, disc], |r| r.get(0))
        .optional()?
        .flatten();
    let disc_total: Option<i32> = c.query_row("SELECT MAX(disc_number) FROM tracks WHERE album_id = ?1", [&album_id], |r| r.get(0))?;
    let gain: Option<(Option<f64>, Option<f64>)> = c
        .query_row(
            "SELECT track_gain_db, track_peak FROM sources WHERE track_id = ?1 AND kind = 'file'
             ORDER BY preferred DESC, quality_score DESC LIMIT 1",
            [track_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (gain_db, peak) = gain.unwrap_or((None, None));
    Ok(TagSet {
        title: Some(title),
        artist: Some(artist),
        artists,
        album: Some(album),
        album_artist: Some(album_artist),
        album_artists,
        track_number: number,
        track_total,
        disc_number: Some(disc),
        disc_total,
        disc_subtitle: disc_title,
        date: date.clone(),
        original_date: date,
        genres,
        label,
        catalog_number: catno,
        isrc,
        comment,
        lyrics,
        bpm: bpm.map(|b| b as f32),
        key,
        compilation: album_type == "compilation",
        mb_track_id: mbtrack,
        mb_recording_id: rec,
        mb_release_id: rel,
        mb_release_group_id: rg,
        mb_artist_ids: artist_mbids,
        mb_album_artist_ids: album_artist_mbids,
        release_type: Some(album_type),
        release_country: country,
        replaygain_track_gain: gain_db.map(|g| g as f32),
        replaygain_track_peak: peak.map(|p| p as f32),
        ..Default::default()
    })
}

/// Album with its exportable tracks (tracks without a stored file are skipped).
pub fn load_album(c: &Connection, album_id: &str) -> Result<ExportAlbum> {
    let (title, artist_credit, year, cover_hash): (String, String, Option<i32>, Option<String>) = c
        .query_row("SELECT title, artist_credit, year, cover_hash FROM albums WHERE id = ?1", [album_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?
        .ok_or_else(|| Error::not_found("album"))?;
    let mut st = c.prepare_cached(
        "SELECT t.id, t.disc_number, t.track_number, t.title,
                (SELECT s.object_key || char(31) || s.object_hash || char(31) || COALESCE(s.size_bytes, 0) FROM sources s
                  WHERE s.track_id = t.id AND s.kind = 'file' AND s.object_key IS NOT NULL AND s.object_hash IS NOT NULL
                  ORDER BY s.preferred DESC, s.quality_score DESC LIMIT 1)
         FROM tracks t WHERE t.album_id = ?1 ORDER BY t.disc_number, t.track_number, t.sort_key",
    )?;
    let rows: Vec<(String, i32, Option<i32>, String, Option<String>)> =
        st.query_map([album_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
    let mut tracks = Vec::new();
    for (id, disc, number, title, best) in rows {
        let Some(best) = best else { continue };
        let mut parts = best.split('\u{1f}');
        let (Some(key), Some(hash), Some(size)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let ext = key.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_else(|| "bin".into());
        let tags = track_tags(c, &id)?;
        tracks.push(ExportTrack {
            track_id: id,
            disc,
            number,
            title,
            object_key: key.to_string(),
            object_hash: hash.to_string(),
            ext,
            size: size.parse().unwrap_or(0),
            tags,
        });
    }
    let discs = tracks.iter().map(|t| t.disc).collect::<std::collections::BTreeSet<_>>().len() as i32;
    Ok(ExportAlbum { id: album_id.to_string(), title, artist_credit, year, cover_hash, discs, tracks })
}

/// Local (cached) copy of a stored audio object.
pub async fn local_object(s: &AppState, key: &str, hash: &str, ext: &str) -> Result<PathBuf> {
    let name = format!("{hash}.{ext}");
    let storage = s.storage.clone();
    let key = key.to_string();
    s.cache.get_or_create(Area::Originals, &name, move |tmp| async move { storage.get_to_file(&key, &tmp).await }).await
}

/// Cover image bytes and extension (from magic bytes).
pub async fn cover_bytes(s: &AppState, hash: &str) -> Option<(Vec<u8>, &'static str, &'static str)> {
    let bytes = s.storage.get_bytes(&Storage::art_key(hash)).await.ok()?;
    let (ext, mime) = image_kind(&bytes);
    Some((bytes.to_vec(), ext, mime))
}

pub fn image_kind(b: &[u8]) -> (&'static str, &'static str) {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        ("png", "image/png")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        ("webp", "image/webp")
    } else if b.starts_with(b"GIF8") {
        ("gif", "image/gif")
    } else {
        ("jpg", "image/jpeg")
    }
}

pub fn front_picture(bytes: &[u8], mime: &str) -> Picture {
    Picture { mime: mime.to_string(), kind: PictureKind::Front, data: bytes.to_vec() }
}

/// Copy a stored track to `dest` (atomically), optionally writing library tags + cover.
pub async fn materialise(s: &AppState, t: &ExportTrack, dest: &Path, tags: bool, cover: Option<&Picture>) -> Result<u64> {
    let src = local_object(s, &t.object_key, &t.object_hash, &t.ext).await?;
    // Keep the real extension: lofty picks the tag format from it.
    let tmp = dest.with_file_name(format!(".{}.tmp.{}", jammie_core::ids::new_id(), t.ext));
    tokio::fs::copy(&src, &tmp).await?;
    if tags {
        let (p, tg, cv) = (tmp.clone(), t.tags.clone(), cover.cloned());
        let res = tokio::task::spawn_blocking(move || jammie_media::write_tags(&p, &tg, cv.as_ref()))
            .await
            .map_err(|e| Error::other(e.to_string()))?;
        if let Err(e) = res {
            // Untaggable formats (e.g. raw AAC) are still exported.
            tracing::debug!(error = %e, "could not write tags");
        }
    }
    let len = tokio::fs::metadata(&tmp).await?.len();
    if let Err(e) = tokio::fs::rename(&tmp, dest).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e.into());
    }
    Ok(len)
}

#[derive(Debug, Default, Serialize)]
struct ExportReport {
    path: String,
    albums: usize,
    tracks: usize,
    bytes: u64,
    failed: usize,
    errors: Vec<super::file::FileError>,
}

pub async fn job_export(ctx: JobCtx) -> Result<Option<Value>> {
    let req: ExportRequest = ctx.payload()?;
    let s = ctx.state.clone();
    let target = {
        let (s2, p) = (s.clone(), req.path.clone());
        tokio::task::spawn_blocking(move || paths::resolve_export_dir(&s2, &p)).await.map_err(|e| Error::other(e.to_string()))??
    };
    ctx.set_title(format!("Export to {}", paths::display(&target))).await;
    let album_ids: Vec<String> = match req.album_ids.clone().filter(|v| !v.is_empty()) {
        Some(v) => v,
        None => {
            s.db.read(|c| {
                let mut st = c.prepare("SELECT id FROM albums ORDER BY sort_key")?;
                Ok(st.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
            })
            .await?
        }
    };
    let mut report = ExportReport { path: paths::display(&target), ..Default::default() };
    let total = album_ids.len().max(1);
    for (i, id) in album_ids.iter().enumerate() {
        ctx.check()?;
        let id2 = id.clone();
        let album = match s.db.read(move |c| load_album(c, &id2)).await {
            Ok(a) => a,
            Err(Error::NotFound(_)) => continue,
            Err(e) => return Err(e),
        };
        ctx.progress(i as f32 / total as f32, format!("{} – {}", album.artist_credit, album.title)).await;
        if album.tracks.is_empty() {
            continue;
        }
        let dir = target.join(album.dir());
        tokio::fs::create_dir_all(&dir).await?;
        let cover = match &album.cover_hash {
            Some(h) => cover_bytes(&s, h).await,
            None => None,
        };
        if let Some((bytes, ext, _)) = &cover {
            let p = dir.join(format!("cover.{ext}"));
            if tokio::fs::metadata(&p).await.map(|m| m.len() != bytes.len() as u64).unwrap_or(true) {
                tokio::fs::write(&p, bytes).await?;
            }
        }
        let pic = cover.as_ref().map(|(b, _, mime)| front_picture(b, mime));
        for t in &album.tracks {
            ctx.check()?;
            let dest = dir.join(album.file_name(t));
            // Unchanged untagged copies are skipped on re-export.
            if !req.write_tags && tokio::fs::metadata(&dest).await.is_ok_and(|m| m.len() as i64 == t.size && t.size > 0) {
                report.tracks += 1;
                continue;
            }
            match materialise(&s, t, &dest, req.write_tags, pic.as_ref()).await {
                Ok(n) => {
                    report.tracks += 1;
                    report.bytes += n;
                }
                Err(e) => {
                    report.failed += 1;
                    if report.errors.len() < 500 {
                        report.errors.push(super::file::FileError { path: dest.to_string_lossy().to_string(), error: e.to_string() });
                    }
                    if matches!(e, Error::Io(_)) && is_disk_full(&e) {
                        return Err(e);
                    }
                }
            }
        }
        report.albums += 1;
    }
    s.events.notify(
        if report.failed > 0 { "warning" } else { "info" },
        format!("Exported {} tracks from {} albums to {}", report.tracks, report.albums, report.path),
    );
    Ok(Some(serde_json::to_value(&report)?))
}

fn is_disk_full(e: &Error) -> bool {
    let s = e.to_string().to_ascii_lowercase();
    s.contains("no space") || s.contains("disk full") || s.contains("not enough space")
}
