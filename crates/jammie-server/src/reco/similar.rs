//! Similar artists: external similarity (Last.fm / MusicBrainz / Deezer, refreshed by
//! enrichment) blended with genre overlap computed locally. Each entry lists its reasons.

use std::collections::HashMap;

use jammie_api::*;
use jammie_core::Result;
use jammie_core::db::util::Params;
use rusqlite::{Connection, params};

use super::profile;
use crate::library::summary;
use crate::search::query::GenreIndex;

const W_EXTERNAL: f32 = 1.0;
const W_GENRE: f32 = 0.5;
const W_CO_LISTEN: f32 = 0.4;

fn artist_genres(c: &Connection, ids: Option<&[String]>) -> Result<HashMap<String, HashMap<String, f32>>> {
    let mut out: HashMap<String, HashMap<String, f32>> = HashMap::new();
    let mut ps = Params::new();
    let filter = match ids {
        Some(ids) => format!("AND entity_id IN ({})", ps.push_list(ids.iter().cloned())),
        None => String::new(),
    };
    let mut st = c.prepare(&format!("SELECT entity_id, genre_id, weight FROM effective_genres WHERE entity_type = 'artist' {filter}"))?;
    for r in st.query_map(&ps.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)? as f32)))? {
        let (a, g, w) = r?;
        out.entry(a).or_default().insert(g, w);
    }
    Ok(out)
}

fn cos(a: &HashMap<String, f32>, b: &HashMap<String, f32>) -> (f32, Vec<String>) {
    let mut dot = 0.0;
    let mut shared: Vec<(String, f32)> = vec![];
    for (g, x) in a {
        if let Some(y) = b.get(g) {
            dot += x * y;
            shared.push((g.clone(), x.min(*y)));
        }
    }
    let na = a.values().map(|v| v * v).sum::<f32>().sqrt();
    let nb = b.values().map(|v| v * v).sum::<f32>().sqrt();
    shared.sort_by(|x, y| y.1.total_cmp(&x.1));
    if na == 0.0 || nb == 0.0 { (0.0, vec![]) } else { (dot / (na * nb), shared.into_iter().map(|(g, _)| g).collect()) }
}

/// Artists whose tracks are played in the same sessions as `artist_id`'s (count of sessions).
fn co_listened(c: &Connection, artist_id: &str) -> Result<HashMap<String, i64>> {
    let window = 45 * jammie_core::time::MINUTE;
    let mut st = c.prepare(&format!(
        "WITH mine AS (SELECT p.id, p.device_id, p.started_at FROM plays p JOIN track_artists ta ON ta.track_id = p.track_id
                       WHERE ta.artist_id = ?1 AND ta.role = 'main' AND p.imported_from IS NULL ORDER BY p.started_at DESC LIMIT 500)
         SELECT ta2.artist_id, COUNT(DISTINCT m.id) FROM mine m
         JOIN plays p2 ON p2.device_id IS m.device_id AND p2.started_at BETWEEN m.started_at - {window} AND m.started_at + {window}
         JOIN track_artists ta2 ON ta2.track_id = p2.track_id AND ta2.role = 'main'
         WHERE ta2.artist_id != ?1 GROUP BY ta2.artist_id HAVING COUNT(DISTINCT m.id) >= 2 ORDER BY 2 DESC LIMIT 50"
    ))?;
    Ok(st.query_map([artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
}

fn source_label(src: &str) -> &str {
    match src {
        "lastfm" => "Last.fm",
        "musicbrainz" => "MusicBrainz",
        "deezer" => "Deezer",
        "listenbrainz" => "ListenBrainz",
        "spotify" => "Spotify",
        "cooccurrence" => "Shared releases",
        other => other,
    }
}

pub fn for_artist(c: &Connection, artist_id: &str, limit: usize) -> Result<SimilarArtists> {
    let gi = GenreIndex::load(c)?;
    let limit = limit.clamp(1, 100);
    let mut entries: HashMap<String, (f32, Vec<Reason>)> = HashMap::new();
    let mut bump = |id: &str, r: Reason| {
        let e = entries.entry(id.to_string()).or_insert((0.0, vec![]));
        e.0 += r.contribution;
        e.1.push(r);
    };

    // External similarity (library artists only here).
    for (other, score, sources) in profile::similar_in_library(c, artist_id, 60)? {
        let srcs: Vec<&str> = sources.split(',').map(source_label).collect();
        bump(
            &other,
            Reason {
                feature: "similar_artist".into(),
                label: format!("{} similarity {:.0}%", srcs.join(" / "), score * 100.0),
                contribution: score * W_EXTERNAL,
                value: score,
            },
        );
    }
    // Genre overlap.
    let all = artist_genres(c, None)?;
    if let Some(mine) = all.get(artist_id) {
        for (other, theirs) in &all {
            if other == artist_id {
                continue;
            }
            let (v, shared) = cos(mine, theirs);
            if v >= 0.45 {
                let names: Vec<&str> = shared.iter().take(3).filter_map(|g| gi.name(g)).collect();
                bump(other, Reason { feature: "genre".into(), label: format!("Shares {}", names.join(", ")), contribution: v * W_GENRE, value: v });
            }
        }
    }
    // Listening sessions.
    for (other, n) in co_listened(c, artist_id)? {
        let v = n as f32 / (n as f32 + 3.0);
        bump(&other, Reason { feature: "co_listen".into(), label: format!("Played in the same sessions {n}×"), contribution: v * W_CO_LISTEN, value: v });
    }

    let mut ranked: Vec<(String, f32, Vec<Reason>)> = entries.into_iter().map(|(id, (s, r))| (id, s, r)).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(limit);
    let ids: Vec<String> = ranked.iter().map(|r| r.0.clone()).collect();
    let mut sums: HashMap<String, ArtistSummary> = summary::artist_summaries(c, &ids)?.into_iter().map(|a| (a.id.clone(), a)).collect();
    let in_library = ranked
        .into_iter()
        .filter_map(|(id, score, mut reasons)| {
            let a = sums.remove(&id)?;
            reasons.sort_by(|x, y| y.contribution.total_cmp(&x.contribution));
            Some(SimilarArtist { name: a.name.clone(), mbid: None, image_url: None, artist: Some(a), score, reasons })
        })
        .collect();

    let mut st = c.prepare(
        "SELECT MIN(other_name), MAX(score), MAX(other_mbid), MAX(other_image_url), group_concat(DISTINCT source)
         FROM artist_similarity WHERE artist_id = ?1 AND other_artist_id IS NULL
         GROUP BY jm_match_key(other_name) ORDER BY MAX(score) DESC LIMIT ?2",
    )?;
    let not_in_library = st
        .query_map(params![artist_id, limit as i64], |r| {
            let score = r.get::<_, f64>(1)? as f32;
            let sources: String = r.get(4)?;
            let srcs: Vec<&str> = sources.split(',').map(source_label).collect();
            Ok(SimilarArtist {
                artist: None,
                name: r.get(0)?,
                mbid: r.get(2)?,
                image_url: r.get(3)?,
                score,
                reasons: vec![Reason {
                    feature: "similar_artist".into(),
                    label: format!("{} similarity {:.0}%", srcs.join(" / "), score * 100.0),
                    contribution: score,
                    value: score,
                }],
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(SimilarArtists { in_library, not_in_library })
}

/// Artists you don't have yet, aggregated over your most played (and loved) artists.
pub fn recommended(c: &Connection, limit: usize) -> Result<Vec<SimilarArtist>> {
    // Your artists with an affinity weight 0.3..1 by rank.
    let mut st = c.prepare(
        "SELECT ta.artist_id, a.name, SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) + 20 * COUNT(t.loved_at) AS w
         FROM track_artists ta JOIN tracks t ON t.id = ta.track_id JOIN artists a ON a.id = ta.artist_id
         LEFT JOIN track_stats ts ON ts.track_id = ta.track_id
         WHERE ta.role = 'main' GROUP BY ta.artist_id HAVING w > 0 ORDER BY w DESC LIMIT 60",
    )?;
    let mut mine: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    if mine.is_empty() {
        let mut st = c.prepare(
            "SELECT ta.artist_id, a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.role = 'main'
             GROUP BY ta.artist_id ORDER BY COUNT(*) DESC LIMIT 15",
        )?;
        mine = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    }
    let n = mine.len().max(1) as f32;
    let mut agg: HashMap<String, (String, Option<String>, Option<String>, f32, Vec<Reason>)> = HashMap::new();
    // Several sources (Last.fm, Deezer, ListenBrainz) agreeing make a stronger case:
    // combined = 1 - Π(1 - score).
    let mut st = c.prepare(
        "SELECT other_name, score, other_mbid, other_image_url, jm_match_key(other_name), source
         FROM artist_similarity WHERE artist_id = ?1 AND other_artist_id IS NULL",
    )?;
    for (rank, (id, name)) in mine.iter().enumerate() {
        let affinity = 1.0 - 0.7 * rank as f32 / n;
        let rows = st.query_map([id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })?;
        let mut per: HashMap<String, (String, f32, Option<String>, Option<String>, Vec<String>)> = HashMap::new();
        for row in rows {
            let (other, score, mbid, image, key, source) = row?;
            let e = per.entry(key).or_insert((other, 1.0, None, None, vec![]));
            e.1 *= 1.0 - score.clamp(0.0, 0.999);
            e.2 = e.2.take().or(mbid);
            e.3 = e.3.take().or(image);
            e.4.push(source_label(&source).to_string());
        }
        let mut list: Vec<(String, (String, f32, Option<String>, Option<String>, Vec<String>))> = per.into_iter().collect();
        list.sort_by(|a, b| a.1.1.total_cmp(&b.1.1));
        for (key, (other, miss, mbid, image, sources)) in list.into_iter().take(60) {
            let score = 1.0 - miss;
            let e = agg.entry(key).or_insert((other, None, None, 0.0, vec![]));
            e.1 = e.1.take().or(mbid);
            e.2 = e.2.take().or(image);
            let contribution = score * affinity;
            e.3 += contribution;
            e.4.push(Reason { feature: "similar_artist".into(), label: format!("Similar to {name} ({:.0}%, {})", score * 100.0, sources.join(" + ")), contribution, value: score });
        }
    }
    // Similarity rows can predate an artist joining the library ("daine"), or spell it
    // differently ("Purity Filter" for "purity://filter"): leave out anyone you have.
    let blocked = super::blocked::Blocked::load(c)?;
    let mine_now: std::collections::HashSet<String> = {
        let mut st = c.prepare("SELECT a.name FROM artists a WHERE EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = a.id)")?;
        st.query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .map(|n| jammie_core::text::compact_artist_key(n))
            .collect()
    };
    let mut out: Vec<SimilarArtist> = agg
        .into_values()
        .filter(|(name, ..)| !mine_now.contains(&jammie_core::text::compact_artist_key(name)) && !blocked.artist(name))
        .map(|(name, mbid, image_url, score, mut reasons)| {
            reasons.sort_by(|a, b| b.contribution.total_cmp(&a.contribution));
            reasons.truncate(4);
            SimilarArtist { artist: None, name, mbid, image_url, score, reasons }
        })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out.truncate(limit.clamp(1, 1000));
    Ok(out)
}
