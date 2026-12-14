//! Artist discographies (`remote_albums`): MusicBrainz release groups (or, for artists unknown to
//! MusicBrainz, a provider's artist page), matched against the library, with automatically
//! discovered streamable sources for releases the library lacks.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use jammie_api::{AlbumSummary, Discography, DiscographyEntry, DiscographySource, RemoteAlbum};
use jammie_core::{Error, Result, ids, text, time};
use jammie_metadata::MbReleaseGroupSummary;
use jammie_sources::SearchKinds;
use jammie_sources::matcher::{AlbumQuery, MIN_SCORE, resolve_album};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::enrich::{DiscographyJob, album_type_from_mb, discography_dedupe, soft};
use crate::jobs::JobCtx;
use crate::library::summary::{album_summaries, album_type_str, parse_album_type};
use crate::state::AppState;

/// Unmatched releases searched on streaming providers per refresh (politeness).
const MAX_SOURCE_LOOKUPS: usize = 12;
/// Don't search the same release again within this window.
const SOURCE_RECHECK: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct UpsertStats {
    pub inserted: usize,
    pub updated: usize,
    pub removed: usize,
    pub in_library: usize,
}

/// A library album of the artist, for matching.
struct LibAlbum {
    id: String,
    rg: Option<String>,
    exact: String,
    clean: String,
}

fn library_albums(c: &Connection, artist_id: &str) -> Result<Vec<LibAlbum>> {
    let mut st = c.prepare(
        "SELECT DISTINCT al.id, al.title, al.mb_release_group_id FROM album_artists aa JOIN albums al ON al.id = aa.album_id
         WHERE aa.artist_id = ?1",
    )?;
    let rows = st
        .query_map([artist_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .map(|(id, title, rg)| LibAlbum { id, rg, exact: text::match_key(&title), clean: text::match_key(&text::clean_title(&title)) })
        .collect())
}

/// Assign library albums to discography entries `(rg id or None, title)`: by release-group id,
/// then exact title, then cleaned title ("Album (Deluxe Edition)" ≡ "Album"). Each library album
/// is used once; an album identified as another release group is never matched by title.
fn match_library(lib: &[LibAlbum], entries: &[(Option<String>, String)]) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; entries.len()];
    let mut used: HashSet<&str> = HashSet::new();
    for (i, (rg, _)) in entries.iter().enumerate() {
        if let Some(rg) = rg {
            if let Some(a) = lib.iter().find(|a| a.rg.as_deref() == Some(rg.as_str()) && !used.contains(a.id.as_str())) {
                used.insert(&a.id);
                out[i] = Some(a.id.clone());
            }
        }
    }
    let rg_ids: HashSet<&str> = entries.iter().filter_map(|(rg, _)| rg.as_deref()).collect();
    // An album already identified as one of this artist's release groups is taken; one identified
    // as something outside the list (e.g. a compilation we don't show) is fair game for titles.
    let title_ok = |a: &LibAlbum, rg: &Option<String>| match (&a.rg, rg) {
        (Some(have), Some(want)) => have == want || !rg_ids.contains(have.as_str()),
        _ => true,
    };
    for exact in [true, false] {
        for (i, (rg, title)) in entries.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let key = if exact { text::match_key(title) } else { text::match_key(&text::clean_title(title)) };
            if key.is_empty() {
                continue;
            }
            let hit = lib.iter().find(|a| {
                !used.contains(a.id.as_str()) && title_ok(a, rg) && if exact { a.exact == key } else { a.clean == key }
            });
            if let Some(a) = hit {
                used.insert(&a.id);
                out[i] = Some(a.id.clone());
            }
        }
    }
    out
}

pub fn caa_rg_cover(rg: &str) -> String {
    format!("https://coverartarchive.org/release-group/{rg}/front-250")
}

/// Upsert MusicBrainz release groups for an artist. Dismissed flags and found sources survive;
/// entries no longer on MusicBrainz (and provider-derived entries) are removed unless dismissed.
pub fn upsert_release_groups(c: &Connection, artist_id: &str, rgs: &[MbReleaseGroupSummary]) -> Result<UpsertStats> {
    let now = time::now_ms();
    let mut stats = UpsertStats::default();
    let rgs: Vec<&MbReleaseGroupSummary> = rgs.iter().filter(|g| !g.id.is_empty() && !g.title.trim().is_empty()).collect();
    let lib = library_albums(c, artist_id)?;
    let entries: Vec<(Option<String>, String)> = rgs.iter().map(|g| (Some(g.id.clone()), g.title.clone())).collect();
    let matches = match_library(&lib, &entries);
    let mut seen: Vec<String> = Vec::new();
    for (g, lib_id) in rgs.iter().zip(matches) {
        let atype = album_type_str(album_type_from_mb(g.primary_type.as_deref(), &g.secondary_types));
        let secondary: Vec<String> = g.secondary_types.iter().map(|s| s.to_lowercase()).collect();
        let date = g.first_release_date.as_deref().and_then(time::normalize_date);
        let year = date.as_deref().and_then(time::year_of);
        if lib_id.is_some() {
            stats.in_library += 1;
        }
        let existing: Option<String> = c
            .query_row("SELECT id FROM remote_albums WHERE artist_id = ?1 AND mb_release_group_id = ?2", params![artist_id, g.id], |r| r.get(0))
            .optional()?;
        match existing {
            Some(id) => {
                c.execute(
                    "UPDATE remote_albums SET title = ?1, album_type = ?2, secondary_types = ?3, release_date = ?4, year = ?5,
                       cover_url = ?6, library_album_id = ?7, refreshed_at = ?8 WHERE id = ?9",
                    params![g.title.trim(), atype, serde_json::to_string(&secondary)?, date, year, caa_rg_cover(&g.id), lib_id, now, id],
                )?;
                stats.updated += 1;
            }
            None => {
                c.execute(
                    "INSERT INTO remote_albums (id, artist_id, title, album_type, secondary_types, release_date, year, mb_release_group_id,
                       cover_url, track_count, library_album_id, sources, dismissed, refreshed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, '[]', 0, ?11)",
                    params![
                        ids::new_id(),
                        artist_id,
                        g.title.trim(),
                        atype,
                        serde_json::to_string(&secondary)?,
                        date,
                        year,
                        g.id,
                        caa_rg_cover(&g.id),
                        lib_id,
                        now
                    ],
                )?;
                stats.inserted += 1;
            }
        }
        seen.push(g.id.clone());
    }
    // Remove what MusicBrainz no longer lists (and provider-derived rows, now redundant).
    let mut st = c.prepare("SELECT id, mb_release_group_id FROM remote_albums WHERE artist_id = ?1 AND dismissed = 0")?;
    let rows: Vec<(String, Option<String>)> = st.query_map([artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    let seen: HashSet<String> = seen.into_iter().collect();
    for (id, rg) in rows {
        if rg.as_ref().is_none_or(|rg| !seen.contains(rg)) {
            c.execute("DELETE FROM remote_albums WHERE id = ?1", [id])?;
            stats.removed += 1;
        }
    }
    Ok(stats)
}

/// Upsert a provider's album list for an artist MusicBrainz doesn't know (rows without a
/// release-group id, keyed by title). The provider album itself is the entry's source.
pub fn upsert_provider_albums(c: &Connection, artist_id: &str, albums: &[RemoteAlbum]) -> Result<UpsertStats> {
    let now = time::now_ms();
    let mut stats = UpsertStats::default();
    let lib = library_albums(c, artist_id)?;
    let mut st = c.prepare("SELECT id, title FROM remote_albums WHERE artist_id = ?1 AND mb_release_group_id IS NULL")?;
    let existing: Vec<(String, String)> = st.query_map([artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    let mut by_key: HashMap<String, String> = existing.iter().map(|(id, t)| (text::match_key(t), id.clone())).collect();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let albums: Vec<&RemoteAlbum> = albums.iter().filter(|a| !a.title.trim().is_empty()).collect();
    let entries: Vec<(Option<String>, String)> = albums.iter().map(|a| (None, a.title.clone())).collect();
    let matches = match_library(&lib, &entries);
    for (a, lib_id) in albums.iter().zip(matches) {
        let key = text::match_key(&a.title);
        if !seen_keys.insert(key.clone()) {
            continue;
        }
        if lib_id.is_some() {
            stats.in_library += 1;
        }
        let src = vec![DiscographySource {
            provider: a.provider,
            id: a.id.clone(),
            url: a.url.clone(),
            title: a.title.clone(),
            confidence: 1.0,
            track_count: a.track_count,
        }];
        let atype = a.album_type.map(album_type_str);
        let date = a.release_date.as_deref().and_then(time::normalize_date);
        let year = a.year.or(date.as_deref().and_then(time::year_of));
        match by_key.remove(&key) {
            Some(id) => {
                c.execute(
                    "UPDATE remote_albums SET title = ?1, album_type = COALESCE(?2, album_type), release_date = ?3, year = ?4, cover_url = ?5,
                       track_count = ?6, library_album_id = ?7, sources = ?8, refreshed_at = ?9 WHERE id = ?10",
                    params![a.title.trim(), atype, date, year, a.artwork_url, a.track_count, lib_id, serde_json::to_string(&src)?, now, id],
                )?;
                stats.updated += 1;
            }
            None => {
                c.execute(
                    "INSERT INTO remote_albums (id, artist_id, title, album_type, secondary_types, release_date, year, mb_release_group_id,
                       cover_url, track_count, library_album_id, sources, dismissed, refreshed_at)
                     VALUES (?1, ?2, ?3, ?4, '[]', ?5, ?6, NULL, ?7, ?8, ?9, ?10, 0, ?11)",
                    params![ids::new_id(), artist_id, a.title.trim(), atype, date, year, a.artwork_url, a.track_count, lib_id, serde_json::to_string(&src)?, now],
                )?;
                stats.inserted += 1;
            }
        }
    }
    // Leftovers the provider no longer lists.
    for id in by_key.into_values() {
        stats.removed += c.execute("DELETE FROM remote_albums WHERE id = ?1 AND dismissed = 0", [id])?;
    }
    Ok(stats)
}

pub fn is_stale(refreshed_at: Option<i64>, days: i32) -> bool {
    refreshed_at.is_none_or(|t| time::now_ms() - t > days.max(1) as i64 * time::DAY)
}

/// Whether a refresh job for the artist is queued or running.
pub fn refreshing(c: &Connection, artist_id: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE dedupe_key = ?1 AND status IN ('queued', 'running'))",
        [discography_dedupe(artist_id)],
        |r| r.get(0),
    )?)
}

/// The stored discography, newest first. Library matches are refreshed on read so albums
/// identified since the last refresh show up as owned.
pub fn load(c: &Connection, artist_id: &str) -> Result<Discography> {
    let refreshed_at: Option<i64> = c
        .query_row("SELECT discography_refreshed_at FROM artists WHERE id = ?1", [artist_id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::not_found("artist"))?;
    let mut st = c.prepare(
        "SELECT id, title, album_type, secondary_types, release_date, year, mb_release_group_id, cover_url, track_count,
                library_album_id, sources, dismissed
         FROM remote_albums WHERE artist_id = ?1
         ORDER BY year IS NULL, year DESC, release_date DESC, title",
    )?;
    struct Row {
        e: DiscographyEntry,
        lib: Option<String>,
    }
    let rows: Vec<Row> = st
        .query_map([artist_id], |r| {
            let atype: Option<String> = r.get(2)?;
            let secondary: String = r.get(3)?;
            let sources: String = r.get(10)?;
            Ok(Row {
                e: DiscographyEntry {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    album_type: atype.as_deref().map(parse_album_type),
                    secondary_types: serde_json::from_str(&secondary).unwrap_or_default(),
                    year: r.get(5)?,
                    release_date: r.get(4)?,
                    cover_url: r.get(7)?,
                    mb_release_group_id: r.get(6)?,
                    track_count: r.get(8)?,
                    library_album: None,
                    sources: serde_json::from_str(&sources).unwrap_or_default(),
                    dismissed: r.get::<_, i64>(11)? != 0,
                },
                lib: r.get(9)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    // Release groups identified in the library since the last refresh.
    let mut st = c.prepare(
        "SELECT al.mb_release_group_id, al.id FROM albums al
         WHERE al.mb_release_group_id IN (SELECT mb_release_group_id FROM remote_albums WHERE artist_id = ?1 AND library_album_id IS NULL)",
    )?;
    let late: HashMap<String, String> = st.query_map([artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    let lib_ids: Vec<String> = rows
        .iter()
        .filter_map(|r| r.lib.clone().or_else(|| r.e.mb_release_group_id.as_ref().and_then(|g| late.get(g).cloned())))
        .collect();
    let summaries: HashMap<String, AlbumSummary> = album_summaries(c, &lib_ids)?.into_iter().map(|a| (a.id.clone(), a)).collect();
    let entries = rows
        .into_iter()
        .map(|mut r| {
            let lib = r.lib.or_else(|| r.e.mb_release_group_id.as_ref().and_then(|g| late.get(g).cloned()));
            r.e.library_album = lib.and_then(|id| summaries.get(&id).cloned());
            r.e
        })
        .collect();
    Ok(Discography { artist_id: artist_id.to_string(), refreshed_at, refreshing: refreshing(c, artist_id)?, entries })
}

/// Hide (or un-hide) a discography entry.
pub fn dismiss(c: &Connection, artist_id: &str, entry_id: &str, dismissed: bool) -> Result<()> {
    let n = c.execute(
        "UPDATE remote_albums SET dismissed = ?1 WHERE id = ?2 AND artist_id = ?3",
        params![dismissed as i64, entry_id, artist_id],
    )?;
    if n == 0 {
        return Err(Error::not_found("discography entry"));
    }
    Ok(())
}

/// Find the artist on the first streaming provider (by priority) that knows the exact name and
/// return its album list.
async fn provider_discography(s: &AppState, name: &str, notes: &mut Vec<String>) -> Option<Vec<RemoteAlbum>> {
    let integ = s.integrations.get(&s.settings);
    let sources = integ.sources.clone();
    let key = text::artist_key(name);
    for p in sources.priority() {
        let Some(res) = soft(notes, jammie_sources::provider_name(p), sources.search(p, name, SearchKinds::ARTISTS, 5).await) else {
            continue;
        };
        let Some(artist) = res.artists.iter().find(|a| text::artist_key(&a.name) == key) else { continue };
        if let Some(detail) = soft(notes, jammie_sources::provider_name(p), sources.artist(p, &artist.id).await) {
            if !detail.albums.is_empty() {
                return Some(detail.albums);
            }
        }
    }
    None
}

/// Search streamable sources for releases the library doesn't have (sequential, bounded).
async fn find_sources(ctx: &JobCtx, artist_id: &str, artist_name: &str, force: bool, notes: &mut Vec<String>) -> Result<usize> {
    let s = &ctx.state;
    let integ = s.integrations.get(&s.settings);
    let sources = integ.sources.clone();
    let priority = sources.priority();
    if priority.is_empty() {
        return Ok(0);
    }
    let id = artist_id.to_string();
    let todo: Vec<(String, String, Option<i32>, Option<i32>)> = s
        .db
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT id, title, year, track_count FROM remote_albums
                 WHERE artist_id = ?1 AND library_album_id IS NULL AND dismissed = 0 AND mb_release_group_id IS NOT NULL
                 ORDER BY CASE album_type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 ELSE 2 END, year IS NULL, year DESC",
            )?;
            Ok(st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    let mut done = 0;
    for (entry_id, title, year, track_count) in todo {
        if done >= MAX_SOURCE_LOOKUPS {
            break;
        }
        let marker = format!("disco-src:{entry_id}");
        if !force && s.provider_cache.get::<bool>(&marker).await.is_some() {
            continue;
        }
        ctx.check()?;
        ctx.progress(0.5 + 0.45 * (done as f32 / MAX_SOURCE_LOOKUPS as f32), format!("Looking for “{title}”")).await;
        let q = AlbumQuery { title: title.clone(), artist: artist_name.to_string(), year, track_count };
        match resolve_album(&sources, &q, &priority, 3).await {
            Ok(found) => {
                let list: Vec<DiscographySource> = found
                    .into_iter()
                    .filter(|r| r.score >= MIN_SCORE)
                    .map(|r| DiscographySource {
                        provider: r.album.provider,
                        id: r.album.id,
                        url: r.album.url,
                        title: r.album.title,
                        confidence: r.score,
                        track_count: r.album.track_count,
                    })
                    .collect();
                let tc = list.iter().find_map(|x| x.track_count);
                let json = serde_json::to_string(&list)?;
                let eid = entry_id.clone();
                s.db
                    .write(move |tx| {
                        Ok(tx.execute(
                            "UPDATE remote_albums SET sources = ?1, track_count = COALESCE(track_count, ?2) WHERE id = ?3",
                            params![json, tc, eid],
                        )?)
                    })
                    .await?;
                s.provider_cache.put(&marker, &true, Some(SOURCE_RECHECK)).await;
            }
            Err(Error::NotConfigured(_)) => break,
            Err(e) => notes.push(format!("sources for “{title}”: {e}")),
        }
        done += 1;
        // Be polite to the providers.
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    Ok(done)
}

/// `discography.refresh` job.
pub async fn job(ctx: JobCtx) -> Result<Option<Value>> {
    let p: DiscographyJob = ctx.payload()?;
    let s = ctx.state.clone();
    let id = p.artist_id.clone();
    let row: Option<(String, Option<String>)> = s
        .db
        .read(move |c| Ok(c.query_row("SELECT name, mbid FROM artists WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?))
        .await?;
    let Some((name, mut mbid)) = row else {
        return Ok(Some(json!({ "skipped": "artist no longer exists" })));
    };
    ctx.set_title(format!("Discography of {name}")).await;
    let settings = s.settings.get();
    let integ = s.integrations.get(&s.settings);
    let mut notes = Vec::new();

    ctx.progress(0.05, "Looking up MusicBrainz").await;
    if mbid.is_none() && !crate::enrich::is_various(&name) {
        mbid = super::artist::resolve_mbid(&s, &p.artist_id, &name).await?;
        if let Some(m) = mbid.clone() {
            let id = p.artist_id.clone();
            s.db
                .write(move |tx| {
                    if !crate::library::overridden(tx, "artist", &id)?.contains("mbid") {
                        tx.execute(
                            "UPDATE artists SET mbid = ?1 WHERE id = ?2 AND mbid IS NULL AND NOT EXISTS (SELECT 1 FROM artists WHERE mbid = ?1)",
                            params![m, id],
                        )?;
                    }
                    Ok(())
                })
                .await?;
        }
    }
    let stats = if let Some(m) = &mbid {
        if p.force {
            s.provider_cache.invalidate(&format!("mb:artist-rgs:{m}")).await;
        }
        let rgs = integ.meta.mb.artist_release_groups(m).await?;
        let id = p.artist_id.clone();
        Some(s.db.write(move |tx| upsert_release_groups(tx, &id, &rgs)).await?)
    } else if settings.library.discography_find_sources {
        ctx.progress(0.2, "Looking up streaming providers").await;
        match provider_discography(&s, &name, &mut notes).await {
            Some(albums) => {
                let id = p.artist_id.clone();
                Some(s.db.write(move |tx| upsert_provider_albums(tx, &id, &albums)).await?)
            }
            None => None,
        }
    } else {
        None
    };
    ctx.check()?;

    let mut searched = 0;
    if settings.library.discography_find_sources && mbid.is_some() {
        searched = find_sources(&ctx, &p.artist_id, &name, p.force, &mut notes).await?;
    }
    // How popular each release is (Discover lists what's missing most popular first).
    if let Err(e) = refresh_popularity(&s, &p.artist_id).await {
        notes.push(format!("Last.fm popularity: {e}"));
    }
    // Touching the artist row also emits the `changed` event clients wait for.
    let id = p.artist_id.clone();
    s.db
        .write(move |tx| Ok(tx.execute("UPDATE artists SET discography_refreshed_at = ?1 WHERE id = ?2", params![time::now_ms(), id])?))
        .await?;
    Ok(Some(json!({
        "mbid": mbid,
        "inserted": stats.as_ref().map(|x| x.inserted),
        "updated": stats.as_ref().map(|x| x.updated),
        "removed": stats.as_ref().map(|x| x.removed),
        "in_library": stats.as_ref().map(|x| x.in_library),
        "source_lookups": searched,
        "notes": notes,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_api::{AlbumType, RemoteProvider};

    fn rg(id: &str, title: &str, primary: &str, secondary: &[&str], date: &str) -> MbReleaseGroupSummary {
        MbReleaseGroupSummary {
            id: id.into(),
            title: title.into(),
            primary_type: Some(primary.into()),
            secondary_types: secondary.iter().map(|s| s.to_string()).collect(),
            first_release_date: Some(date.into()),
            ..Default::default()
        }
    }

    fn seed(c: &Connection) -> (String, String, String) {
        let now = time::now_ms();
        let artist = ids::new_id();
        c.execute(
            "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, 'Slowdive', 'slowdive', 'Slowdive', 'slowdive', ?2, ?2)",
            params![artist, now],
        )
        .unwrap();
        let mut albums = Vec::new();
        for (title, rg) in [("Souvlaki", Some("rg-souvlaki")), ("Pygmalion (Remastered)", None::<&str>)] {
            let id = ids::new_id();
            c.execute(
                "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, mb_release_group_id, added_at, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3, 'Slowdive', ?4, ?5, ?5, ?5)",
                params![id, title, text::match_key(title), rg, now],
            )
            .unwrap();
            c.execute("INSERT INTO album_artists (album_id, artist_id, position, role) VALUES (?1, ?2, 0, 'main')", params![id, artist]).unwrap();
            albums.push(id);
        }
        (artist, albums[0].clone(), albums[1].clone())
    }

    #[tokio::test]
    async fn upsert_and_match() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (artist, souvlaki, pygmalion) = seed(tx);
            let rgs = vec![
                rg("rg-just", "Just for a Day", "Album", &[], "1991-09-02"),
                rg("rg-souvlaki", "Souvlaki", "Album", &[], "1993-05-17"),
                rg("rg-pyg", "Pygmalion", "Album", &[], "1995-02-06"),
                rg("rg-live", "Live at Roskilde", "Album", &["Live"], "2014"),
                rg("rg-ep", "5 EP", "EP", &[], "1993"),
            ];
            let st = upsert_release_groups(tx, &artist, &rgs)?;
            assert_eq!(st, UpsertStats { inserted: 5, updated: 0, removed: 0, in_library: 2 });

            let d = load(tx, &artist)?;
            assert_eq!(d.entries.len(), 5);
            assert_eq!(d.entries[0].title, "Live at Roskilde", "newest first");
            assert_eq!(d.entries[0].album_type, Some(AlbumType::Live));
            let by_title = |t: &str| d.entries.iter().find(|e| e.title == t).unwrap().clone();
            assert_eq!(by_title("Souvlaki").library_album.unwrap().id, souvlaki, "matched by release group");
            assert_eq!(by_title("Pygmalion").library_album.unwrap().id, pygmalion, "matched by cleaned title");
            assert!(by_title("Just for a Day").library_album.is_none());
            assert_eq!(by_title("5 EP").album_type, Some(AlbumType::Ep));
            assert!(by_title("Souvlaki").cover_url.unwrap().contains("release-group/rg-souvlaki"));

            // Dismiss one, then refresh with a list where it and another entry are gone.
            let live = by_title("Live at Roskilde").id;
            dismiss(tx, &artist, &live, true)?;
            tx.execute("UPDATE remote_albums SET sources = '[{\"x\":1}]' WHERE mb_release_group_id = 'rg-just'", [])?;
            let st = upsert_release_groups(tx, &artist, &rgs[..3])?;
            assert_eq!(st.removed, 1, "the EP is gone; the dismissed live album stays");
            assert_eq!(st.updated, 3);
            let d = load(tx, &artist)?;
            assert_eq!(d.entries.len(), 4);
            assert!(d.entries.iter().find(|e| e.id == live).unwrap().dismissed);
            let sources: String = tx.query_row("SELECT sources FROM remote_albums WHERE mb_release_group_id = 'rg-just'", [], |r| r.get(0))?;
            assert_eq!(sources, "[{\"x\":1}]", "found sources survive a refresh");
            assert!(dismiss(tx, &artist, "nope", true).is_err());
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn identified_album_shows_as_owned_before_refresh() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (artist, _, pygmalion) = seed(tx);
            upsert_release_groups(tx, &artist, &[rg("rg-other", "Outside", "Album", &[], "2000")])?;
            tx.execute("UPDATE albums SET mb_release_group_id = 'rg-other' WHERE id = ?1", [&pygmalion])?;
            let d = load(tx, &artist)?;
            assert_eq!(d.entries[0].library_album.as_ref().map(|a| a.id.clone()), Some(pygmalion));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn title_matching_rules() {
        let lib = vec![
            LibAlbum { id: "a".into(), rg: None, exact: text::match_key("Album"), clean: text::match_key("Album") },
            LibAlbum { id: "b".into(), rg: Some("rg-x".into()), exact: text::match_key("Other"), clean: text::match_key("Other") },
        ];
        let entries = vec![
            (Some("rg-deluxe".to_string()), "Album (Deluxe Edition)".to_string()),
            (Some("rg-album".to_string()), "Album".to_string()),
            (Some("rg-y".to_string()), "Other".to_string()),
            (Some("rg-x".to_string()), "Renamed".to_string()),
        ];
        let m = match_library(&lib, &entries);
        // Exact title wins over the cleaned deluxe title; each album used once; rg id wins.
        assert_eq!(m, vec![None, Some("a".into()), None, Some("b".into())]);
    }

    #[tokio::test]
    async fn provider_albums_for_unknown_artists() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (artist, souvlaki, _) = seed(tx);
            let mk = |id: &str, title: &str| RemoteAlbum {
                provider: RemoteProvider::Bandcamp,
                id: id.into(),
                url: format!("https://x.bandcamp.com/album/{id}"),
                title: title.into(),
                artist: "Slowdive".into(),
                artist_id: None,
                year: Some(2023),
                release_date: None,
                artwork_url: None,
                track_count: Some(8),
                album_type: Some(AlbumType::Album),
                tracks: vec![],
                library_album_id: None,
            };
            let st = upsert_provider_albums(tx, &artist, &[mk("everything", "Everything Is Alive"), mk("souvlaki", "Souvlaki")])?;
            assert_eq!((st.inserted, st.in_library), (2, 1));
            let d = load(tx, &artist)?;
            let e = d.entries.iter().find(|e| e.title == "Everything Is Alive").unwrap();
            assert_eq!(e.sources.len(), 1);
            assert_eq!(e.sources[0].provider, RemoteProvider::Bandcamp);
            assert_eq!(d.entries.iter().find(|e| e.title == "Souvlaki").unwrap().library_album.as_ref().unwrap().id, souvlaki);
            let st = upsert_provider_albums(tx, &artist, &[mk("everything", "Everything Is Alive")])?;
            assert_eq!((st.updated, st.removed), (1, 1));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn staleness() {
        assert!(is_stale(None, 14));
        assert!(!is_stale(Some(time::now_ms() - time::DAY), 14));
        assert!(is_stale(Some(time::now_ms() - 15 * time::DAY), 14));
    }
}

/// Keep the discographies of library artists fresh in the background, so Discover can list
/// what's missing across the whole library. Most-played artists first, at low priority (a
/// refresh someone asks for runs before these). Returns the number queued.
pub async fn enqueue_stale(s: &AppState) -> Result<usize> {
    let cutoff = time::now_ms() - super::FRESH_DAYS * time::DAY;
    let stale: Vec<(String, String)> = s
        .db
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT a.id, a.name FROM artists a
                 WHERE EXISTS (SELECT 1 FROM album_artists aa WHERE aa.artist_id = a.id AND aa.role = 'main')
                   AND (a.discography_refreshed_at IS NULL OR a.discography_refreshed_at < ?1)
                   AND (a.mbid IS NULL OR a.mbid != ?2)
                 ORDER BY (SELECT COALESCE(SUM(ts.play_count + ts.imported_plays), 0) FROM track_artists ta JOIN track_stats ts ON ts.track_id = ta.track_id
                           WHERE ta.artist_id = a.id) DESC, a.created_at
                 LIMIT 500",
            )?;
            Ok(st
                .query_map(params![cutoff, crate::ingest::place::VARIOUS_ARTISTS_MBID], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    // Release popularity (Last.fm) for discographies fetched before it was recorded.
    let cutoff2 = time::now_ms() - super::FRESH_DAYS * time::DAY;
    let unranked: Vec<(String, String)> = s
        .db
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT a.id, a.name FROM artists a WHERE a.discography_refreshed_at IS NOT NULL
                   AND (a.popularity_refreshed_at IS NULL OR a.popularity_refreshed_at < ?1) LIMIT 500",
            )?;
            Ok(st.query_map([cutoff2], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    for (id, name) in unranked {
        let job = super::DiscographyJob { artist_id: id.clone(), force: false };
        let opts = crate::jobs::EnqueueOpts { dedupe_key: Some(format!("discography-popularity:{id}")), priority: -6, ..Default::default() };
        let _ = s.jobs.enqueue("discography.popularity", format!("Popularity of {name}'s releases"), job, opts).await;
    }
    // Similar artists from Deezer and ListenBrainz for library artists (Discover works without Last.fm).
    let unsimilar: Vec<(String, String)> = s
        .db
        .read(|c| {
            let mut st = c.prepare(
                "SELECT a.id, a.name FROM artists a
                 WHERE EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = a.id)
                   AND NOT EXISTS (SELECT 1 FROM artist_similarity x WHERE x.artist_id = a.id AND x.source IN ('deezer', 'listenbrainz'))
                 LIMIT 500",
            )?;
            Ok(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    for (id, name) in unsimilar {
        if s.provider_cache.get::<bool>(&format!("similar-multi:{id}")).await.is_some() {
            continue;
        }
        let opts = crate::jobs::EnqueueOpts { dedupe_key: Some(format!("similar:{id}")), priority: -4, ..Default::default() };
        let _ = s.jobs.enqueue("similar.refresh", format!("Similar artists of {name}"), serde_json::json!({ "artist_id": id }), opts).await;
    }
    let mut queued = 0;
    for (id, name) in stale {
        if super::is_various(&name) {
            continue;
        }
        let job = super::DiscographyJob { artist_id: id.clone(), force: false };
        let opts = crate::jobs::EnqueueOpts { dedupe_key: Some(super::discography_dedupe(&id)), priority: -5, ..Default::default() };
        if s.jobs.enqueue("discography.refresh", format!("Discography of {name}"), job, opts).await.is_ok() {
            queued += 1;
        }
    }
    Ok(queued)
}

/// Match an artist's Last.fm top albums to its discography entries (by title) and store their
/// play counts as `popularity` (0 for releases outside the top list).
pub fn store_popularity(c: &Connection, artist_id: &str, top: &[jammie_metadata::LfmAlbum]) -> Result<usize> {
    let key = |t: &str| text::match_key(&text::clean_title(t));
    let counts: HashMap<String, i64> = top.iter().filter_map(|a| Some((key(&a.name), a.playcount?))).collect();
    let rows: Vec<(String, String)> = {
        let mut st = c.prepare("SELECT id, title FROM remote_albums WHERE artist_id = ?1")?;
        st.query_map([artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?
    };
    let mut matched = 0;
    for (id, title) in rows {
        let n = counts.get(&key(&title)).copied().unwrap_or(0);
        matched += (n > 0) as usize;
        c.execute("UPDATE remote_albums SET popularity = ?1 WHERE id = ?2", params![n, id])?;
    }
    c.execute("UPDATE artists SET popularity_refreshed_at = ?1 WHERE id = ?2", params![time::now_ms(), artist_id])?;
    Ok(matched)
}

/// Look up how popular an artist's releases are (Last.fm) and store it.
pub async fn refresh_popularity(s: &AppState, artist_id: &str) -> Result<()> {
    let id = artist_id.to_string();
    let name: String = s.db.read(move |c| Ok(c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get(0))?)).await?;
    let Some(lastfm) = s.integrations.get(&s.settings).meta.lastfm.clone() else { return Ok(()) };
    let top = match lastfm.artist_top_albums(&name, 100).await {
        Ok(top) => top,
        // Not on Last.fm: no numbers (stored as 0, so it isn't looked up again for a month).
        Err(Error::NotFound(_)) => vec![],
        Err(e) => return Err(e),
    };
    let id = artist_id.to_string();
    s.db.write(move |c| store_popularity(c, &id, &top)).await?;
    Ok(())
}

/// `discography.popularity` job: release popularity for artists whose discography is known
/// but whose numbers are missing or a month old.
pub async fn job_popularity(ctx: JobCtx) -> Result<Option<Value>> {
    let job: DiscographyJob = ctx.payload()?;
    refresh_popularity(&ctx.state, &job.artist_id).await?;
    Ok(None)
}

/// Look one release up on the streaming providers and store the matches (the same search as
/// the discography refresh, for releases it hasn't reached). Returns its sources.
pub async fn lookup_entry_sources(s: &AppState, entry_id: &str) -> Result<Vec<DiscographySource>> {
    let id = entry_id.to_string();
    let row: Option<(String, Option<i32>, Option<i32>, String, String)> = s
        .db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT ra.title, ra.year, ra.track_count, a.name, ra.sources FROM remote_albums ra JOIN artists a ON a.id = ra.artist_id WHERE ra.id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?)
        })
        .await?;
    let Some((title, year, track_count, artist, existing)) = row else { return Err(Error::not_found("discography entry")) };
    let have: Vec<DiscographySource> = serde_json::from_str(&existing).unwrap_or_default();
    let marker = format!("disco-src:{entry_id}");
    if !have.is_empty() || s.provider_cache.get::<bool>(&marker).await.is_some() {
        return Ok(have);
    }
    let integ = s.integrations.get(&s.settings);
    let sources = integ.sources.clone();
    let priority = sources.priority();
    let q = AlbumQuery { title, artist, year, track_count };
    let found = resolve_album(&sources, &q, &priority, 3).await?;
    let list: Vec<DiscographySource> = found
        .into_iter()
        .filter(|r| r.score >= MIN_SCORE)
        .map(|r| DiscographySource {
            provider: r.album.provider,
            id: r.album.id,
            url: r.album.url,
            title: r.album.title,
            confidence: r.score,
            track_count: r.album.track_count,
        })
        .collect();
    let tc = list.iter().find_map(|x| x.track_count);
    let json = serde_json::to_string(&list)?;
    let eid = entry_id.to_string();
    s.db
        .write(move |tx| Ok(tx.execute("UPDATE remote_albums SET sources = ?1, track_count = COALESCE(track_count, ?2) WHERE id = ?3", params![json, tc, eid])?))
        .await?;
    s.provider_cache.put(&marker, &true, Some(SOURCE_RECHECK)).await;
    Ok(list)
}
