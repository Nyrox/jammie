//! Listening history: play reports (idempotent, offline-friendly), stats and the home feed.

use std::collections::HashMap;

use jammie_api::*;
use jammie_core::{Error, Result, time};
use rusqlite::{Connection, OptionalExtension, params};

use crate::library::summary;

/// Store play reports. Ids are client generated so retries/offline replays are idempotent.
pub fn record(c: &Connection, device_id: &str, plays: &[PlayReport]) -> Result<ReportPlaysResult> {
    let mut accepted = 0;
    let mut duplicates = 0;
    let now = time::now_ms();
    for p in plays {
        if p.id.is_empty() || p.id.len() > 64 {
            return Err(Error::invalid("play id must be 1..64 characters"));
        }
        if p.track_id.is_none() && p.remote.is_none() {
            return Err(Error::invalid("a play needs track_id or remote"));
        }
        // Clamp nonsense from clients with broken clocks.
        let started_at = p.started_at.clamp(0, now + time::DAY);
        let ms_played = p.ms_played.clamp(0, 24 * time::HOUR);
        let (track_id, song_group, album_id): (Option<String>, Option<String>, Option<String>) = match &p.track_id {
            Some(t) => c
                .query_row("SELECT id, song_group, album_id FROM tracks WHERE id = ?1", [t], |r| Ok((Some(r.get(0)?), r.get(1)?, r.get(2)?)))
                .optional()?
                .unwrap_or((None, None, None)),
            None => (None, None, None),
        };
        // A play of a deleted track is still kept as a remote-style record.
        let remote_json = match (&track_id, &p.remote) {
            (None, Some(r)) => Some(serde_json::to_string(r)?),
            _ => None,
        };
        if track_id.is_none() && remote_json.is_none() {
            duplicates += 1; // unknown track and nothing to describe it: drop silently
            continue;
        }
        let completed = p.completed || p.duration_ms.is_some_and(|d| d > 0 && ms_played * 10 >= d * 9);
        let n = c.execute(
            "INSERT OR IGNORE INTO plays (id, track_id, song_group, album_id, started_at, ms_played, duration_ms, completed, skipped,
                                          device_id, context_type, context_id, source_kind, remote)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                p.id,
                track_id,
                song_group,
                album_id,
                started_at,
                ms_played,
                p.duration_ms,
                completed as i64,
                (p.skipped && !completed) as i64,
                device_id,
                p.context.as_ref().map(|c| c.kind.clone()),
                p.context.as_ref().and_then(|c| c.id.clone()),
                if track_id.is_some() { "library" } else { "remote" },
                remote_json,
            ],
        )?;
        if n == 1 { accepted += 1 } else { duplicates += 1 }
    }
    Ok(ReportPlaysResult { accepted, duplicates })
}

pub fn history(c: &Connection, limit: u32, offset: i64) -> Result<Page<PlayHistoryItem>> {
    let total: i64 = c.query_row("SELECT COUNT(*) FROM plays", [], |r| r.get(0))?;
    let mut st = c.prepare(
        "SELECT p.id, p.started_at, p.ms_played, p.completed, p.skipped, p.track_id, p.remote, d.name, p.context_type, p.context_id
         FROM plays p LEFT JOIN devices d ON d.id = p.device_id ORDER BY p.started_at DESC LIMIT ?1 OFFSET ?2",
    )?;
    let rows: Vec<(String, i64, i64, bool, bool, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>)> = st
        .query_map(params![limit, offset], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get::<_, i64>(4)? != 0,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let ids: Vec<String> = rows.iter().filter_map(|r| r.5.clone()).collect();
    let tracks: HashMap<String, TrackSummary> = summary::track_summaries(c, &ids)?.into_iter().map(|t| (t.id.clone(), t)).collect();
    let n = rows.len();
    let items = rows
        .into_iter()
        .map(|(id, started_at, ms_played, completed, skipped, tid, remote, device, ctype, cid)| PlayHistoryItem {
            id,
            started_at,
            ms_played,
            completed,
            skipped,
            track: tid.and_then(|t| tracks.get(&t).cloned()),
            remote: remote.and_then(|r| serde_json::from_str(&r).ok()),
            device_name: device,
            context: ctype.map(|kind| PlayContext { kind, id: cid }),
        })
        .collect();
    let next = offset + n as i64;
    Ok(Page { items, next_cursor: (next < total).then(|| crate::util::offset_cursor(next)), total: Some(total) })
}

pub fn range_start(r: StatsRange) -> i64 {
    let now = time::now_ms();
    match r {
        StatsRange::Week => now - 7 * time::DAY,
        StatsRange::Month => now - 30 * time::DAY,
        StatsRange::Quarter => now - 91 * time::DAY,
        StatsRange::Year => now - 365 * time::DAY,
        StatsRange::All => 0,
    }
}

/// Top tracks by plays in a range. With `All`, imported play counts (Jellyfin) count too.
pub fn top_tracks(c: &Connection, range: StatsRange, limit: u32) -> Result<Vec<TopTrack>> {
    let since = range_start(range);
    let rows: Vec<(String, i64, i64)> = if range == StatsRange::All {
        let mut st = c.prepare(
            "SELECT track_id, play_count + imported_plays AS n, ms_played FROM track_stats WHERE play_count + imported_plays > 0
             ORDER BY n DESC, last_played_at DESC LIMIT ?1",
        )?;
        st.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    } else {
        let mut st = c.prepare(
            "SELECT track_id, SUM(completed) AS n, SUM(ms_played) FROM plays WHERE started_at >= ?1 AND track_id IS NOT NULL
             GROUP BY track_id HAVING n > 0 ORDER BY n DESC, MAX(started_at) DESC LIMIT ?2",
        )?;
        st.query_map(params![since, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let map: HashMap<String, TrackSummary> = summary::track_summaries(c, &ids)?.into_iter().map(|t| (t.id.clone(), t)).collect();
    Ok(rows
        .into_iter()
        .filter_map(|(id, plays, ms)| map.get(&id).cloned().map(|track| TopTrack { track, plays, ms_played: ms }))
        .collect())
}

pub fn top_albums(c: &Connection, range: StatsRange, limit: u32) -> Result<Vec<TopAlbum>> {
    let since = range_start(range);
    let rows: Vec<(String, i64, i64)> = if range == StatsRange::All {
        let mut st = c.prepare(
            "SELECT t.album_id, SUM(s.play_count + s.imported_plays) AS n, SUM(s.ms_played) FROM track_stats s JOIN tracks t ON t.id = s.track_id
             GROUP BY t.album_id HAVING n > 0 ORDER BY n DESC LIMIT ?1",
        )?;
        st.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    } else {
        let mut st = c.prepare(
            "SELECT p.album_id, SUM(p.completed) AS n, SUM(p.ms_played) FROM plays p WHERE p.started_at >= ?1 AND p.album_id IS NOT NULL
               AND p.album_id IN (SELECT id FROM albums)
             GROUP BY p.album_id HAVING n > 0 ORDER BY n DESC LIMIT ?2",
        )?;
        st.query_map(params![since, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let map: HashMap<String, AlbumSummary> = summary::album_summaries(c, &ids)?.into_iter().map(|a| (a.id.clone(), a)).collect();
    Ok(rows
        .into_iter()
        .filter_map(|(id, plays, ms)| map.get(&id).cloned().map(|album| TopAlbum { album, plays, ms_played: ms }))
        .collect())
}

pub fn top_artists(c: &Connection, range: StatsRange, limit: u32) -> Result<Vec<TopArtist>> {
    let since = range_start(range);
    let rows: Vec<(String, i64, i64)> = if range == StatsRange::All {
        let mut st = c.prepare(
            "SELECT ta.artist_id, SUM(s.play_count + s.imported_plays) AS n, SUM(s.ms_played) FROM track_stats s
             JOIN track_artists ta ON ta.track_id = s.track_id AND ta.role = 'main'
             GROUP BY ta.artist_id HAVING n > 0 ORDER BY n DESC LIMIT ?1",
        )?;
        st.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    } else {
        let mut st = c.prepare(
            "SELECT ta.artist_id, SUM(p.completed) AS n, SUM(p.ms_played) FROM plays p
             JOIN track_artists ta ON ta.track_id = p.track_id AND ta.role = 'main'
             WHERE p.started_at >= ?1 GROUP BY ta.artist_id HAVING n > 0 ORDER BY n DESC LIMIT ?2",
        )?;
        st.query_map(params![since, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let map: HashMap<String, ArtistSummary> = summary::artist_summaries(c, &ids)?.into_iter().map(|a| (a.id.clone(), a)).collect();
    Ok(rows
        .into_iter()
        .filter_map(|(id, plays, ms)| map.get(&id).cloned().map(|artist| TopArtist { artist, plays, ms_played: ms }))
        .collect())
}

/// Local-time bucketing is the client's job; days/hours here are UTC.
pub fn overview(c: &Connection, range: StatsRange) -> Result<ListeningOverview> {
    let since = range_start(range);
    let (plays, ms_played, distinct_tracks, skips): (i64, i64, i64, i64) = c.query_row(
        "SELECT COALESCE(SUM(completed), 0), COALESCE(SUM(ms_played), 0), COUNT(DISTINCT COALESCE(song_group, track_id)), COALESCE(SUM(skipped), 0)
         FROM plays WHERE started_at >= ?1",
        [since],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let distinct_artists: i64 = c.query_row(
        "SELECT COUNT(DISTINCT ta.artist_id) FROM plays p JOIN track_artists ta ON ta.track_id = p.track_id AND ta.role = 'main' WHERE p.started_at >= ?1",
        [since],
        |r| r.get(0),
    )?;
    let mut st = c.prepare(
        "SELECT strftime('%Y-%m-%d', started_at / 1000, 'unixepoch') AS d, SUM(completed), SUM(ms_played) FROM plays
         WHERE started_at >= ?1 GROUP BY d ORDER BY d",
    )?;
    let by_day = st
        .query_map([since.max(time::now_ms() - 366 * time::DAY)], |r| Ok(DayStat { day: r.get(0)?, plays: r.get(1)?, ms_played: r.get(2)? }))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut by_hour = vec![0i64; 24];
    let mut st = c.prepare("SELECT CAST(strftime('%H', started_at / 1000, 'unixepoch') AS INTEGER), SUM(completed) FROM plays WHERE started_at >= ?1 GROUP BY 1")?;
    for row in st.query_map([since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (h, n) = row?;
        if (0..24).contains(&h) {
            by_hour[h as usize] = n;
        }
    }
    let mut st = c.prepare(
        "SELECT g.id, g.name, SUM(p.completed * eg.weight) AS n FROM plays p
         JOIN effective_genres eg ON eg.entity_type = 'album' AND eg.entity_id = p.album_id
         JOIN genres g ON g.id = eg.genre_id
         WHERE p.started_at >= ?1 GROUP BY g.id ORDER BY n DESC LIMIT 12",
    )?;
    let top_genres = st
        .query_map([since], |r| Ok(GenreStat { genre: GenreRef { id: r.get(0)?, name: r.get(1)? }, plays: r.get::<_, f64>(2)?.round() as i64 }))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ListeningOverview { range, plays, ms_played, distinct_tracks, distinct_artists, skips, by_day, by_hour, top_genres })
}

/// Recently played contexts (albums, playlists, artists, radios) de-duplicated, newest first.
pub fn recent_contexts(c: &Connection, limit: usize) -> Result<Vec<RecentContext>> {
    let mut st = c.prepare(
        "SELECT COALESCE(context_type, 'album'), COALESCE(context_id, album_id), MAX(started_at) AS at, MAX(track_id)
         FROM plays WHERE started_at >= ?1 GROUP BY 1, 2 ORDER BY at DESC LIMIT ?2",
    )?;
    let rows: Vec<(String, Option<String>, i64, Option<String>)> = st
        .query_map(params![time::now_ms() - 90 * time::DAY, (limit * 3) as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for (kind, id, played_at, track_id) in rows {
        let mut rc = RecentContext { kind: kind.clone(), id: id.clone(), played_at, album: None, playlist: None, artist: None, track: None, label: None };
        match (kind.as_str(), id.as_deref()) {
            ("album", Some(id)) => rc.album = summary::album_summaries(c, &[id.to_string()])?.pop(),
            ("playlist", Some(id)) => rc.playlist = summary::playlist_summaries(c, &[id.to_string()])?.pop(),
            ("artist", Some(id)) => rc.artist = summary::artist_summaries(c, &[id.to_string()])?.pop(),
            ("radio" | "mix", _) => {
                rc.label = id.clone();
                rc.track = track_id.and_then(|t| summary::track_summaries(c, &[t]).ok()).and_then(|mut v| v.pop());
            }
            _ => rc.track = track_id.and_then(|t| summary::track_summaries(c, &[t]).ok()).and_then(|mut v| v.pop()),
        }
        let useful = rc.album.is_some() || rc.playlist.is_some() || rc.artist.is_some() || rc.track.is_some();
        if useful {
            out.push(rc);
        }
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

pub fn recently_added(c: &Connection, limit: u32, offset: i64) -> Result<Page<AlbumSummary>> {
    let total: i64 = c.query_row("SELECT COUNT(*) FROM albums", [], |r| r.get(0))?;
    let mut st = c.prepare("SELECT id FROM albums ORDER BY added_at DESC, id DESC LIMIT ?1 OFFSET ?2")?;
    let ids: Vec<String> = st.query_map(params![limit, offset], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let n = ids.len();
    let next = offset + n as i64;
    Ok(Page { items: summary::album_summaries(c, &ids)?, next_cursor: (next < total).then(|| crate::util::offset_cursor(next)), total: Some(total) })
}

pub fn random_albums(c: &Connection, limit: u32, seed: i64) -> Result<Vec<AlbumSummary>> {
    let mut st = c.prepare(&format!(
        "SELECT id FROM albums ORDER BY ((rowid * 2654435761 + {}) % 4294967291) LIMIT ?1",
        seed.rem_euclid(1_000_000_007)
    ))?;
    let ids: Vec<String> = st.query_map([limit], |r| r.get(0))?.collect::<Result<_, _>>()?;
    summary::album_summaries(c, &ids)
}

/// Albums loved/played a lot in the past but not touched in months.
pub fn rediscover(c: &Connection, limit: u32) -> Result<Vec<AlbumSummary>> {
    let cutoff = time::now_ms() - 120 * time::DAY;
    let mut st = c.prepare(
        "SELECT t.album_id, SUM(s.play_count + s.imported_plays) AS n, MAX(s.last_played_at) AS last FROM track_stats s
         JOIN tracks t ON t.id = s.track_id GROUP BY t.album_id
         HAVING n >= 5 AND (last IS NULL OR last < ?1) ORDER BY ((n * 7919 + ?2) % 101) LIMIT ?3",
    )?;
    let ids: Vec<String> = st
        .query_map(params![cutoff, crate::util::day_seed(), limit], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    summary::album_summaries(c, &ids)
}

pub fn loved_tracks(c: &Connection, limit: u32) -> Result<Vec<TrackSummary>> {
    let mut st = c.prepare("SELECT id FROM tracks WHERE loved_at IS NOT NULL ORDER BY loved_at DESC LIMIT ?1")?;
    let ids: Vec<String> = st.query_map([limit], |r| r.get(0))?.collect::<Result<_, _>>()?;
    summary::track_summaries(c, &ids)
}

pub fn home(c: &Connection, mixes: Vec<MixSummary>) -> Result<HomeFeed> {
    Ok(HomeFeed {
        recently_added: recently_added(c, 18, 0)?.items,
        random_albums: random_albums(c, 18, crate::util::period_seed(6))?,
        recent: recent_contexts(c, 12)?,
        top_albums_month: top_albums(c, StatsRange::Month, 12)?,
        top_tracks_month: top_tracks(c, StatsRange::Month, 12)?,
        rediscover: rediscover(c, 12)?,
        loved_tracks: loved_tracks(c, 12)?,
        mixes,
    })
}
