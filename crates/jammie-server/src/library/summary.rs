//! Batch loaders turning library rows into API summaries. Every list/detail endpoint funnels
//! through these so representations are consistent. Results preserve the order of `ids`
//! and silently skip ids that no longer exist.

use std::collections::{BTreeMap, HashMap, HashSet};

use jammie_api::*;
use jammie_core::Result;
use jammie_core::db::util::Params;
use jammie_media::quality_tier;
use rusqlite::Connection;

pub fn parse_album_type(s: &str) -> AlbumType {
    match s {
        "ep" => AlbumType::Ep,
        "single" => AlbumType::Single,
        "compilation" => AlbumType::Compilation,
        "live" => AlbumType::Live,
        "soundtrack" => AlbumType::Soundtrack,
        "remix" => AlbumType::Remix,
        "mixtape" => AlbumType::Mixtape,
        "broadcast" => AlbumType::Broadcast,
        "other" => AlbumType::Other,
        _ => AlbumType::Album,
    }
}

pub fn album_type_str(t: AlbumType) -> &'static str {
    match t {
        AlbumType::Album => "album",
        AlbumType::Ep => "ep",
        AlbumType::Single => "single",
        AlbumType::Compilation => "compilation",
        AlbumType::Live => "live",
        AlbumType::Soundtrack => "soundtrack",
        AlbumType::Remix => "remix",
        AlbumType::Mixtape => "mixtape",
        AlbumType::Broadcast => "broadcast",
        AlbumType::Other => "other",
    }
}

pub fn parse_state(s: &str) -> MetadataState {
    match s {
        "matched" => MetadataState::Matched,
        "review" => MetadataState::Review,
        "unmatched" => MetadataState::Unmatched,
        "manual" => MetadataState::Manual,
        _ => MetadataState::Pending,
    }
}

pub fn rating_u8(v: Option<i64>) -> Option<u8> {
    v.map(|r| r.clamp(0, 10) as u8)
}

/// Minimal source info used for quality decisions.
#[derive(Debug, Clone)]
pub struct SourceLite {
    pub id: String,
    pub track_id: String,
    pub kind: String,
    pub provider: String,
    pub codec: Option<String>,
    pub lossless: bool,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub bit_depth: Option<i32>,
    pub quality_score: i32,
    pub preferred: bool,
    pub gain_db: Option<f64>,
    pub peak: Option<f64>,
}

impl SourceLite {
    pub fn tier(&self) -> QualityTier {
        if self.kind == "remote" {
            return QualityTier::Remote;
        }
        quality_tier(self.codec.as_deref().unwrap_or(""), self.lossless, self.bitrate, self.sample_rate, self.bit_depth)
    }
    pub fn badge(&self) -> QualityBadge {
        QualityBadge {
            tier: self.tier(),
            codec: self.codec.clone(),
            bitrate: self.bitrate,
            sample_rate: self.sample_rate,
            bit_depth: self.bit_depth,
        }
    }
}

pub fn no_quality() -> QualityBadge {
    QualityBadge { tier: QualityTier::None, codec: None, bitrate: None, sample_rate: None, bit_depth: None }
}

/// Pick the source to play: user-preferred first, then files by quality, then remote.
pub fn best_source<'a>(sources: impl IntoIterator<Item = &'a SourceLite>) -> Option<&'a SourceLite> {
    sources.into_iter().max_by_key(|s| (s.preferred, s.kind == "file", s.quality_score))
}

fn tier_rank(t: QualityTier) -> i32 {
    match t {
        QualityTier::HiRes => 6,
        QualityTier::Lossless => 5,
        QualityTier::High => 4,
        QualityTier::Standard => 3,
        QualityTier::Low => 2,
        QualityTier::Remote => 1,
        QualityTier::None => 0,
    }
}

/// Load sources for tracks matching a SQL condition on `t` (the tracks table alias).
fn load_sources(c: &Connection, cond: &str, p: &Params) -> Result<Vec<(String, SourceLite)>> {
    let sql = format!(
        "SELECT t.album_id, s.id, s.track_id, s.kind, s.provider, s.codec, s.lossless, s.bitrate, s.sample_rate,
                s.bit_depth, s.quality_score, s.preferred, s.track_gain_db, s.track_peak
         FROM sources s JOIN tracks t ON t.id = s.track_id WHERE {cond}"
    );
    let mut st = c.prepare(&sql)?;
    let rows = st
        .query_map(&p.as_params()[..], |r| {
            Ok((
                r.get::<_, String>(0)?,
                SourceLite {
                    id: r.get(1)?,
                    track_id: r.get(2)?,
                    kind: r.get(3)?,
                    provider: r.get(4)?,
                    codec: r.get(5)?,
                    lossless: r.get::<_, i64>(6)? != 0,
                    bitrate: r.get(7)?,
                    sample_rate: r.get(8)?,
                    bit_depth: r.get(9)?,
                    quality_score: r.get(10)?,
                    preferred: r.get::<_, i64>(11)? != 0,
                    gain_db: r.get(12)?,
                    peak: r.get(13)?,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn sources_for_tracks(c: &Connection, track_ids: &[String]) -> Result<HashMap<String, Vec<SourceLite>>> {
    let mut out: HashMap<String, Vec<SourceLite>> = HashMap::new();
    for chunk in track_ids.chunks(500) {
        let mut p = Params::new();
        let list = p.push_list(chunk.iter().cloned());
        for (_, s) in load_sources(c, &format!("s.track_id IN ({list})"), &p)? {
            out.entry(s.track_id.clone()).or_default().push(s);
        }
    }
    Ok(out)
}

fn credit_refs(c: &Connection, table: &str, key: &str, ids: &[String]) -> Result<HashMap<String, Vec<ArtistRef>>> {
    let mut out: HashMap<String, Vec<ArtistRef>> = HashMap::new();
    for chunk in ids.chunks(500) {
        let mut p = Params::new();
        let list = p.push_list(chunk.iter().cloned());
        let sql = format!(
            "SELECT x.{key}, ar.id, ar.name FROM {table} x JOIN artists ar ON ar.id = x.artist_id
             WHERE x.{key} IN ({list}) ORDER BY x.{key}, CASE x.role WHEN 'main' THEN 0 ELSE 1 END, x.position"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(&p.as_params()[..], |r| {
            Ok((r.get::<_, String>(0)?, ArtistRef { id: Some(r.get(1)?), name: r.get(2)? }))
        })?;
        for row in rows {
            let (k, a) = row?;
            out.entry(k).or_default().push(a);
        }
    }
    Ok(out)
}

pub fn top_genres(c: &Connection, entity_type: &str, ids: &[String], per: usize) -> Result<HashMap<String, Vec<GenreRef>>> {
    let mut out: HashMap<String, Vec<GenreRef>> = HashMap::new();
    for chunk in ids.chunks(500) {
        let mut p = Params::new();
        let et = p.push(entity_type.to_string());
        let list = p.push_list(chunk.iter().cloned());
        let sql = format!(
            "SELECT eg.entity_id, g.id, g.name FROM effective_genres eg JOIN genres g ON g.id = eg.genre_id
             WHERE eg.entity_type = {et} AND eg.entity_id IN ({list}) ORDER BY eg.entity_id, eg.weight DESC"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(&p.as_params()[..], |r| Ok((r.get::<_, String>(0)?, GenreRef { id: r.get(1)?, name: r.get(2)? })))?;
        for row in rows {
            let (k, g) = row?;
            let v = out.entry(k).or_default();
            if v.len() < per {
                v.push(g);
            }
        }
    }
    Ok(out)
}

fn order<T>(ids: &[String], mut map: HashMap<String, T>) -> Vec<T> {
    let mut seen = HashSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).filter_map(|id| map.remove(id)).collect()
}

pub fn album_summaries(c: &Connection, ids: &[String]) -> Result<Vec<AlbumSummary>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut map: HashMap<String, AlbumSummary> = HashMap::new();
    for chunk in ids.chunks(500) {
        let mut p = Params::new();
        let list = p.push_list(chunk.iter().cloned());
        let sql = format!(
            "SELECT a.id, a.title, a.artist_credit, a.album_type, a.year, a.release_date, a.cover_hash, a.cover_color,
                    a.added_at, a.rating, a.loved_at, a.metadata_state,
                    (SELECT COUNT(*) FROM tracks t WHERE t.album_id = a.id) AS track_count,
                    (SELECT COALESCE(SUM(t.duration_ms), 0) FROM tracks t WHERE t.album_id = a.id) AS duration_ms,
                    (SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0) FROM tracks t JOIN track_stats s ON s.track_id = t.id WHERE t.album_id = a.id) AS plays
             FROM albums a WHERE a.id IN ({list})"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(&p.as_params()[..], |r| {
            Ok(AlbumSummary {
                id: r.get(0)?,
                title: r.get(1)?,
                artist_credit: r.get(2)?,
                artists: vec![],
                album_type: parse_album_type(&r.get::<_, String>(3)?),
                year: r.get(4)?,
                release_date: r.get(5)?,
                cover: r.get(6)?,
                cover_color: r.get(7)?,
                added_at: r.get(8)?,
                rating: rating_u8(r.get(9)?),
                loved: r.get::<_, Option<i64>>(10)?.is_some(),
                metadata_state: parse_state(&r.get::<_, String>(11)?),
                track_count: r.get(12)?,
                duration_ms: r.get(13)?,
                play_count: r.get(14)?,
                quality: no_quality(),
                providers: vec![],
            })
        })?;
        for row in rows {
            let a = row?;
            map.insert(a.id.clone(), a);
        }
        // Sources → quality tier (mode across tracks) and origins.
        let mut by_album: HashMap<String, HashMap<String, Vec<SourceLite>>> = HashMap::new();
        for (album_id, s) in load_sources(c, &format!("t.album_id IN ({list})"), &p)? {
            by_album.entry(album_id).or_default().entry(s.track_id.clone()).or_default().push(s);
        }
        for (album_id, tracks) in by_album {
            let Some(a) = map.get_mut(&album_id) else { continue };
            let mut counts: BTreeMap<i32, (usize, QualityBadge)> = BTreeMap::new();
            let mut origins: Vec<String> = Vec::new();
            for srcs in tracks.values() {
                for s in srcs {
                    if !origins.contains(&s.provider) {
                        origins.push(s.provider.clone());
                    }
                }
                if let Some(b) = best_source(srcs) {
                    let badge = b.badge();
                    let e = counts.entry(tier_rank(badge.tier)).or_insert((0, badge));
                    e.0 += 1;
                }
            }
            if let Some((_, (_, badge))) = counts.into_iter().max_by_key(|(rank, (n, _))| (*n, *rank)) {
                a.quality = badge;
            }
            origins.sort();
            a.providers = origins;
        }
    }
    let ids_vec: Vec<String> = map.keys().cloned().collect();
    let mut credits = credit_refs(c, "album_artists", "album_id", &ids_vec)?;
    for (id, a) in map.iter_mut() {
        a.artists = credits.remove(id).unwrap_or_default();
    }
    Ok(order(ids, map))
}

pub fn track_summaries(c: &Connection, ids: &[String]) -> Result<Vec<TrackSummary>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut map: HashMap<String, TrackSummary> = HashMap::new();
    for chunk in ids.chunks(500) {
        let mut p = Params::new();
        let list = p.push_list(chunk.iter().cloned());
        let sql = format!(
            "SELECT t.id, t.album_id, a.title, a.artist_credit, t.title, t.artist_credit, t.disc_number, t.track_number,
                    t.duration_ms, a.year, a.cover_hash, a.cover_color, t.rating, t.loved_at,
                    COALESCE(st.play_count, 0) + COALESCE(st.imported_plays, 0), st.last_played_at, t.is_bonus,
                    t.song_group, t.added_at
             FROM tracks t JOIN albums a ON a.id = t.album_id LEFT JOIN track_stats st ON st.track_id = t.id
             WHERE t.id IN ({list})"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(&p.as_params()[..], |r| {
            Ok(TrackSummary {
                id: r.get(0)?,
                album_id: r.get(1)?,
                album_title: r.get(2)?,
                album_artist_credit: r.get(3)?,
                title: r.get(4)?,
                artist_credit: r.get(5)?,
                artists: vec![],
                disc_number: r.get(6)?,
                track_number: r.get(7)?,
                duration_ms: r.get(8)?,
                year: r.get(9)?,
                cover: r.get(10)?,
                cover_color: r.get(11)?,
                rating: rating_u8(r.get(12)?),
                loved: r.get::<_, Option<i64>>(13)?.is_some(),
                play_count: r.get(14)?,
                last_played_at: r.get(15)?,
                is_bonus: r.get::<_, i64>(16)? != 0,
                song_group: r.get(17)?,
                added_at: r.get(18)?,
                quality: no_quality(),
                providers: vec![],
                gain_db: None,
                peak: None,
            })
        })?;
        for row in rows {
            let t = row?;
            map.insert(t.id.clone(), t);
        }
    }
    let ids_vec: Vec<String> = map.keys().cloned().collect();
    let sources = sources_for_tracks(c, &ids_vec)?;
    let mut credits = credit_refs(c, "track_artists", "track_id", &ids_vec)?;
    for (id, t) in map.iter_mut() {
        t.artists = credits.remove(id).unwrap_or_default();
        if let Some(srcs) = sources.get(id) {
            let mut origins: Vec<String> = srcs.iter().map(|s| s.provider.clone()).collect();
            origins.sort();
            origins.dedup();
            t.providers = origins;
            if let Some(b) = best_source(srcs) {
                t.quality = b.badge();
                t.gain_db = b.gain_db.map(|g| g as f32);
                t.peak = b.peak.map(|g| g as f32);
            }
        }
    }
    Ok(order(ids, map))
}

pub fn artist_summaries(c: &Connection, ids: &[String]) -> Result<Vec<ArtistSummary>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut map: HashMap<String, ArtistSummary> = HashMap::new();
    for chunk in ids.chunks(500) {
        let mut p = Params::new();
        let list = p.push_list(chunk.iter().cloned());
        let sql = format!(
            "SELECT ar.id, ar.name, ar.sort_name, ar.disambiguation,
                    COALESCE(ar.image_hash, (SELECT a.cover_hash FROM album_artists aa JOIN albums a ON a.id = aa.album_id
                        WHERE aa.artist_id = ar.id AND a.cover_hash IS NOT NULL ORDER BY aa.role = 'main' DESC, a.year DESC LIMIT 1)),
                    (SELECT COUNT(DISTINCT aa.album_id) FROM album_artists aa WHERE aa.artist_id = ar.id AND aa.role = 'main'),
                    (SELECT COUNT(DISTINCT ta.track_id) FROM track_artists ta WHERE ta.artist_id = ar.id),
                    ar.rating, ar.loved_at,
                    (SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0) FROM track_artists ta JOIN track_stats s ON s.track_id = ta.track_id WHERE ta.artist_id = ar.id),
                    ar.created_at
             FROM artists ar WHERE ar.id IN ({list})"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(&p.as_params()[..], |r| {
            Ok(ArtistSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                sort_name: r.get(2)?,
                disambiguation: r.get(3)?,
                image: r.get(4)?,
                album_count: r.get(5)?,
                track_count: r.get(6)?,
                rating: rating_u8(r.get(7)?),
                loved: r.get::<_, Option<i64>>(8)?.is_some(),
                play_count: r.get(9)?,
                added_at: r.get(10)?,
                genres: vec![],
            })
        })?;
        for row in rows {
            let a = row?;
            map.insert(a.id.clone(), a);
        }
    }
    let ids_vec: Vec<String> = map.keys().cloned().collect();
    let mut genres = top_genres(c, "artist", &ids_vec, 3)?;
    for (id, a) in map.iter_mut() {
        a.genres = genres.remove(id).unwrap_or_default();
    }
    Ok(order(ids, map))
}

pub fn playlist_summaries(c: &Connection, ids: &[String]) -> Result<Vec<PlaylistSummary>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut map = HashMap::new();
    let mut p = Params::new();
    let list = p.push_list(ids.iter().cloned());
    let sql = format!(
        "SELECT pl.id, pl.name, pl.description, pl.kind, pl.cover_hash, pl.pinned, pl.created_at, pl.updated_at,
                (SELECT COUNT(*) FROM playlist_items i WHERE i.playlist_id = pl.id),
                (SELECT COALESCE(SUM(t.duration_ms), 0) FROM playlist_items i JOIN tracks t ON t.id = i.track_id WHERE i.playlist_id = pl.id)
         FROM playlists pl WHERE pl.id IN ({list})"
    );
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map(&p.as_params()[..], |r| {
        let kind: String = r.get(3)?;
        Ok(PlaylistSummary {
            id: r.get(0)?,
            name: r.get(1)?,
            description: r.get(2)?,
            kind: match kind.as_str() {
                "smart" => PlaylistKind::Smart,
                "radio" => PlaylistKind::Radio,
                _ => PlaylistKind::Manual,
            },
            cover: r.get(4)?,
            pinned: r.get::<_, i64>(5)? != 0,
            created_at: r.get(6)?,
            updated_at: r.get(7)?,
            track_count: r.get(8)?,
            duration_ms: r.get(9)?,
            covers: vec![],
        })
    })?;
    for row in rows {
        let pl = row?;
        map.insert(pl.id.clone(), pl);
    }
    let mut cov = c.prepare(
        "SELECT DISTINCT a.cover_hash FROM playlist_items i JOIN tracks t ON t.id = i.track_id JOIN albums a ON a.id = t.album_id
         WHERE i.playlist_id = ?1 AND a.cover_hash IS NOT NULL ORDER BY i.position LIMIT 4",
    )?;
    for pl in map.values_mut() {
        pl.covers = cov.query_map([&pl.id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    }
    Ok(order(ids, map))
}

pub fn tag_refs(c: &Connection, entity_type: &str, entity_id: &str) -> Result<Vec<TagRef>> {
    let mut st = c.prepare(
        "SELECT t.id, t.name, t.color FROM entity_tags et JOIN tags t ON t.id = et.tag_id
         WHERE et.entity_type = ?1 AND et.entity_id = ?2 ORDER BY t.name",
    )?;
    Ok(st
        .query_map([entity_type, entity_id], |r| Ok(TagRef { id: r.get(0)?, name: r.get(1)?, color: r.get(2)? }))?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn genre_weights(c: &Connection, entity_type: &str, entity_id: &str) -> Result<Vec<GenreWeight>> {
    let mut st = c.prepare(
        "SELECT g.id, g.name, eg.weight,
                (SELECT group_concat(DISTINCT x.source) FROM entity_genres x
                  WHERE x.entity_type = eg.entity_type AND x.entity_id = eg.entity_id AND x.genre_id = eg.genre_id)
         FROM effective_genres eg JOIN genres g ON g.id = eg.genre_id
         WHERE eg.entity_type = ?1 AND eg.entity_id = ?2 ORDER BY eg.weight DESC",
    )?;
    Ok(st
        .query_map([entity_type, entity_id], |r| {
            let sources: Option<String> = r.get(3)?;
            Ok(GenreWeight {
                id: r.get(0)?,
                name: r.get(1)?,
                weight: r.get::<_, f64>(2)? as f32,
                sources: sources.map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn external_links(c: &Connection, entity_type: &str, entity_id: &str) -> Result<Vec<ExternalLink>> {
    let mut st = c.prepare(
        "SELECT provider, external_id, url, confidence, verified FROM external_links
         WHERE entity_type = ?1 AND entity_id = ?2 ORDER BY verified DESC, confidence DESC",
    )?;
    Ok(st
        .query_map([entity_type, entity_id], |r| {
            Ok(ExternalLink {
                provider: r.get(0)?,
                external_id: r.get(1)?,
                url: r.get(2)?,
                confidence: r.get::<_, f64>(3)? as f32,
                verified: r.get::<_, i64>(4)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn overrides(c: &Connection, entity_type: &str, entity_id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare("SELECT field FROM field_overrides WHERE entity_type = ?1 AND entity_id = ?2 ORDER BY field")?;
    Ok(st.query_map([entity_type, entity_id], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?)
}
