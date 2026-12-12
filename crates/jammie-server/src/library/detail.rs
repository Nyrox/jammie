//! Full artist / album / track detail views.

use jammie_api::*;
use jammie_core::{Error, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::library::summary::{self, parse_state};
use crate::library::provenance;

fn stats_where(c: &Connection, cond: &str, id: &str) -> Result<PlayStats> {
    Ok(c.query_row(
        &format!(
            "SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0), COALESCE(SUM(s.skip_count), 0), COALESCE(SUM(s.ms_played), 0),
                    MIN(s.first_played_at), MAX(s.last_played_at)
             FROM track_stats s WHERE s.track_id IN ({cond})"
        ),
        [id],
        |r| {
            Ok(PlayStats {
                play_count: r.get(0)?,
                skip_count: r.get(1)?,
                ms_played: r.get(2)?,
                first_played_at: r.get(3)?,
                last_played_at: r.get(4)?,
            })
        },
    )?)
}

pub fn artist(c: &Connection, id: &str) -> Result<ArtistDetail> {
    let row = c
        .query_row(
            "SELECT kind, country, begin_date, end_date, bio, bio_source, mbid, metadata_state FROM artists WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| Error::not_found("artist"))?;
    let summary = summary::artist_summaries(c, &[id.to_string()])?.pop().ok_or_else(|| Error::not_found("artist"))?;

    let mut st = c.prepare(
        "SELECT a.id FROM album_artists aa JOIN albums a ON a.id = aa.album_id
         WHERE aa.artist_id = ?1 AND aa.role = 'main'
         ORDER BY COALESCE(a.release_date, printf('%04d', a.year), '9999') DESC, a.sort_key",
    )?;
    let album_ids: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut st = c.prepare(
        "SELECT DISTINCT a.id FROM albums a
         WHERE a.id NOT IN (SELECT album_id FROM album_artists WHERE artist_id = ?1 AND role = 'main')
           AND (a.id IN (SELECT album_id FROM album_artists WHERE artist_id = ?1)
                OR a.id IN (SELECT t.album_id FROM track_artists ta JOIN tracks t ON t.id = ta.track_id WHERE ta.artist_id = ?1))
         ORDER BY a.year DESC",
    )?;
    let appears_ids: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut st = c.prepare(
        "SELECT t.id FROM tracks t LEFT JOIN track_stats s ON s.track_id = t.id
         WHERE t.id IN (SELECT track_id FROM track_artists WHERE artist_id = ?1)
            OR t.album_id IN (SELECT album_id FROM album_artists WHERE artist_id = ?1 AND role = 'main')
         ORDER BY COALESCE(s.play_count, 0) + COALESCE(s.imported_plays, 0) DESC, t.loved_at IS NULL, COALESCE(t.rating, 0) DESC, s.last_played_at DESC
         LIMIT 60",
    )?;
    let mut top_ids: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    // One entry per song (the same song on an album and a compilation shows once).
    let tracks = summary::track_summaries(c, &top_ids)?;
    let mut seen = std::collections::HashSet::new();
    let top_tracks: Vec<TrackSummary> = tracks.into_iter().filter(|t| seen.insert(t.song_group.clone())).take(20).collect();
    top_ids.clear();

    Ok(ArtistDetail {
        kind: row.0,
        country: row.1,
        begin_date: row.2,
        end_date: row.3,
        bio: row.4,
        bio_source: row.5,
        mbid: row.6,
        metadata_state: parse_state(&row.7),
        genres: summary::genre_weights(c, "artist", id)?,
        tags: summary::tag_refs(c, "artist", id)?,
        links: summary::external_links(c, "artist", id)?,
        albums: summary::album_summaries(c, &album_ids)?,
        appears_on: summary::album_summaries(c, &appears_ids)?,
        top_tracks,
        stats: stats_where(
            c,
            "SELECT track_id FROM track_artists WHERE artist_id = ?1 UNION SELECT t.id FROM tracks t JOIN album_artists aa ON aa.album_id = t.album_id WHERE aa.artist_id = ?1 AND aa.role = 'main'",
            id,
        )?,
        overrides: summary::overrides(c, "artist", id)?,
        provenance: provenance(c, "artists", id)?,
        artist: summary,
    })
}

pub fn album(c: &Connection, id: &str) -> Result<AlbumDetail> {
    let row = c
        .query_row(
            "SELECT secondary_types, label, catalog_number, country, comment, mb_release_group_id, mb_release_id, missing_tracks
             FROM albums WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| Error::not_found("album"))?;
    let album = summary::album_summaries(c, &[id.to_string()])?.pop().ok_or_else(|| Error::not_found("album"))?;

    let mut st = c.prepare(
        "SELECT id, disc_number, disc_title FROM tracks WHERE album_id = ?1
         ORDER BY disc_number, track_number IS NULL, track_number, sort_key",
    )?;
    let rows: Vec<(String, i32, Option<String>)> =
        st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let track_ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let mut tracks: std::collections::HashMap<String, TrackSummary> =
        summary::track_summaries(c, &track_ids)?.into_iter().map(|t| (t.id.clone(), t)).collect();
    let mut discs: Vec<Disc> = Vec::new();
    for (tid, disc, title) in rows {
        let Some(t) = tracks.remove(&tid) else { continue };
        match discs.last_mut() {
            Some(d) if d.number == disc => {
                if d.title.is_none() {
                    d.title = title;
                }
                d.tracks.push(t)
            }
            _ => discs.push(Disc { number: disc, title, tracks: vec![t] }),
        }
    }

    let mut st = c.prepare(
        "SELECT mb_release_id, title, disambiguation, date, country, format, track_count FROM album_editions WHERE album_id = ?1 ORDER BY date",
    )?;
    let editions = st
        .query_map([id], |r| {
            Ok(Edition {
                mb_release_id: r.get(0)?,
                title: r.get(1)?,
                disambiguation: r.get(2)?,
                date: r.get(3)?,
                country: r.get(4)?,
                format: r.get(5)?,
                track_count: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // More by the main artist(s).
    let mut st = c.prepare(
        "SELECT DISTINCT a.id FROM album_artists aa JOIN albums a ON a.id = aa.album_id
         WHERE aa.role = 'main' AND aa.album_id != ?1
           AND aa.artist_id IN (SELECT artist_id FROM album_artists WHERE album_id = ?1 AND role = 'main')
           AND (SELECT COUNT(*) FROM album_artists WHERE album_id = ?1 AND role = 'main') <= 3
         ORDER BY a.year DESC LIMIT 24",
    )?;
    let more_ids: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;

    Ok(AlbumDetail {
        secondary_types: serde_json::from_str(&row.0).unwrap_or_default(),
        label: row.1,
        catalog_number: row.2,
        country: row.3,
        comment: row.4,
        mb_release_group_id: row.5,
        mb_release_id: row.6,
        // Filtered again here: tracks can join the album after it was identified.
        missing_tracks: crate::enrich::album::still_missing(serde_json::from_str(&row.7).unwrap_or_default(), &crate::enrich::album::present_tracks(c, id)?),
        discs,
        genres: summary::genre_weights(c, "album", id)?,
        tags: summary::tag_refs(c, "album", id)?,
        links: summary::external_links(c, "album", id)?,
        editions,
        more_by_artist: summary::album_summaries(c, &more_ids)?,
        stats: stats_where(c, "SELECT id FROM tracks WHERE album_id = ?1", id)?,
        overrides: summary::overrides(c, "album", id)?,
        provenance: provenance(c, "albums", id)?,
        album,
    })
}

pub fn source_infos(c: &Connection, track_id: &str) -> Result<Vec<SourceInfo>> {
    let mut st = c.prepare(
        "SELECT id, kind, provider, external_id, external_url, container, codec, bitrate, sample_rate, bit_depth, channels,
                lossless, duration_ms, size_bytes, quality_score, preferred, loudness_lufs, track_gain_db,
                fingerprint IS NOT NULL, original_path, added_at
         FROM sources WHERE track_id = ?1 ORDER BY preferred DESC, kind = 'file' DESC, quality_score DESC",
    )?;
    Ok(st
        .query_map([track_id], |r| {
            let kind: String = r.get(1)?;
            let codec: Option<String> = r.get(6)?;
            let lossless = r.get::<_, i64>(11)? != 0;
            let bitrate: Option<i32> = r.get(7)?;
            let sr: Option<i32> = r.get(8)?;
            let bd: Option<i32> = r.get(9)?;
            Ok(SourceInfo {
                id: r.get(0)?,
                kind: if kind == "file" { SourceKind::File } else { SourceKind::Remote },
                origin: r.get(2)?,
                external_id: r.get(3)?,
                external_url: r.get(4)?,
                container: r.get(5)?,
                quality: if kind == "remote" {
                    QualityTier::Remote
                } else {
                    jammie_media::quality_tier(codec.as_deref().unwrap_or(""), lossless, bitrate, sr, bd)
                },
                codec,
                bitrate,
                sample_rate: sr,
                bit_depth: bd,
                channels: r.get(10)?,
                lossless,
                duration_ms: r.get(12)?,
                size_bytes: r.get(13)?,
                quality_score: r.get(14)?,
                preferred: r.get::<_, i64>(15)? != 0,
                loudness_lufs: r.get::<_, Option<f64>>(16)?.map(|v| v as f32),
                gain_db: r.get::<_, Option<f64>>(17)?.map(|v| v as f32),
                has_fingerprint: r.get(18)?,
                original_path: r.get(19)?,
                added_at: r.get(20)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn track(c: &Connection, id: &str) -> Result<TrackDetail> {
    let row = c
        .query_row(
            "SELECT album_id, mb_recording_id, mb_track_id, isrc, lyrics, bpm, musical_key, disc_title, edition, metadata_state, song_group
             FROM tracks WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<f64>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| Error::not_found("track"))?;
    let track = summary::track_summaries(c, &[id.to_string()])?.pop().ok_or_else(|| Error::not_found("track"))?;
    let album = summary::album_summaries(c, &[row.0.clone()])?.pop().ok_or_else(|| Error::not_found("album"))?;
    let mut st = c.prepare("SELECT id FROM tracks WHERE song_group = ?1 AND id != ?2 ORDER BY added_at")?;
    let others: Vec<String> = st.query_map(params![row.10, id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut genres = summary::genre_weights(c, "track", id)?;
    if genres.is_empty() {
        genres = summary::genre_weights(c, "album", &row.0)?;
    }
    Ok(TrackDetail {
        album,
        mb_recording_id: row.1,
        mb_track_id: row.2,
        isrc: row.3,
        lyrics: row.4,
        bpm: row.5.map(|v| v as f32),
        musical_key: row.6,
        disc_title: row.7,
        edition: row.8,
        sources: source_infos(c, id)?,
        genres,
        tags: summary::tag_refs(c, "track", id)?,
        links: summary::external_links(c, "track", id)?,
        other_appearances: summary::track_summaries(c, &others)?,
        stats: stats_where(c, "SELECT ?1", id)?,
        metadata_state: parse_state(&row.9),
        overrides: summary::overrides(c, "track", id)?,
        provenance: provenance(c, "tracks", id)?,
        track,
    })
}
