//! Home-screen mixes: pre-built radio requests derived from recent listening. A mix is just a
//! `RadioRequest` with a title, so playing it goes through the same explainable engine.

use jammie_api::*;
use jammie_core::db::util::Params;
use jammie_core::{Result, time};
use rusqlite::{Connection, OptionalExtension, params};

use crate::util;

fn covers_for_artists(c: &Connection, artists: &[String], seed: i64) -> Result<(Vec<String>, Option<String>)> {
    if artists.is_empty() {
        return Ok((vec![], None));
    }
    let mut ps = Params::new();
    let list = ps.push_list(artists.iter().cloned());
    let mut st = c.prepare(&format!(
        "SELECT a.cover_hash, a.cover_color, a.id FROM albums a JOIN album_artists aa ON aa.album_id = a.id
         WHERE aa.artist_id IN ({list}) AND aa.role = 'main' AND a.cover_hash IS NOT NULL"
    ))?;
    let mut rows: Vec<(String, Option<String>, String)> =
        st.query_map(&ps.as_params()[..], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    rows.sort_by(|a, b| util::hash_mix(seed, &a.2).cmp(&util::hash_mix(seed, &b.2)));
    let color = rows.first().and_then(|r| r.1.clone());
    let mut covers: Vec<String> = vec![];
    for (h, _, _) in rows {
        if !covers.contains(&h) {
            covers.push(h);
        }
        if covers.len() == 4 {
            break;
        }
    }
    Ok((covers, color))
}

fn covers_for_genre(c: &Connection, genre: &str, seed: i64) -> Result<(Vec<String>, Option<String>)> {
    let mut st = c.prepare(
        "SELECT a.cover_hash, a.cover_color, a.id FROM albums a JOIN effective_genres eg ON eg.entity_type = 'album' AND eg.entity_id = a.id
         WHERE eg.genre_id = ?1 AND a.cover_hash IS NOT NULL ORDER BY eg.weight DESC LIMIT 40",
    )?;
    let mut rows: Vec<(String, Option<String>, String)> = st.query_map([genre], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    rows.sort_by(|a, b| util::hash_mix(seed, &a.2).cmp(&util::hash_mix(seed, &b.2)));
    let color = rows.first().and_then(|r| r.1.clone());
    let mut covers = vec![];
    for (h, _, _) in rows.into_iter().take(4) {
        covers.push(h);
    }
    Ok((covers, color))
}

fn names(c: &Connection, ids: &[String]) -> Result<Vec<String>> {
    let mut out = vec![];
    for id in ids {
        if let Some(n) = c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get::<_, String>(0)).optional()? {
            out.push(n);
        }
    }
    Ok(out)
}

fn list_names(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{} and {}", names[0], names[1]),
        _ => format!("{}, {} and {}", names[0], names[1], names[2]),
    }
}

fn request(seeds: Vec<Seed>, preset: RadioPreset, seed: i64) -> RadioRequest {
    RadioRequest {
        seeds,
        size: Some(60),
        preset: Some(preset),
        random_seed: Some(seed),
        variety: Some(0.4),
        ..Default::default()
    }
}

/// Top artists by plays in the window (falls back to all-time and then library size).
fn top_artists(c: &Connection, since: i64, limit: usize) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT ta.artist_id FROM plays p JOIN track_artists ta ON ta.track_id = p.track_id AND ta.role = 'main'
         WHERE p.started_at >= ?1 GROUP BY ta.artist_id ORDER BY SUM(p.completed) + 0.3 * COUNT(*) DESC LIMIT ?2",
    )?;
    let mut v: Vec<String> = st.query_map(params![since, limit as i64], |r| r.get(0))?.collect::<Result<_, _>>()?;
    if v.len() < limit {
        let mut st = c.prepare(
            "SELECT ta.artist_id FROM track_artists ta LEFT JOIN track_stats ts ON ts.track_id = ta.track_id WHERE ta.role = 'main'
             GROUP BY ta.artist_id ORDER BY SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) DESC, COUNT(*) DESC LIMIT ?1",
        )?;
        for id in st.query_map([limit as i64 * 2], |r| r.get::<_, String>(0))? {
            let id = id?;
            if !v.contains(&id) && v.len() < limit {
                v.push(id);
            }
        }
    }
    Ok(v)
}

/// Top genres by recent listening, falling back to library composition.
fn top_genres(c: &Connection, since: i64, limit: usize) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare(
        "SELECT g.id, g.name FROM plays p JOIN effective_genres eg ON eg.entity_type = 'album' AND eg.entity_id = p.album_id
         JOIN genres g ON g.id = eg.genre_id WHERE p.started_at >= ?1
         GROUP BY g.id ORDER BY SUM(eg.weight) DESC LIMIT ?2",
    )?;
    let mut v: Vec<(String, String)> = st.query_map(params![since, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    if v.len() < limit {
        let mut st = c.prepare(
            "SELECT g.id, g.name FROM effective_genres eg JOIN genres g ON g.id = eg.genre_id WHERE eg.entity_type = 'album'
             GROUP BY g.id HAVING COUNT(*) >= 3 ORDER BY SUM(eg.weight) DESC LIMIT ?1",
        )?;
        for r in st.query_map([limit as i64 * 2], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let r = r?;
            if !v.iter().any(|x| x.0 == r.0) && v.len() < limit {
                v.push(r);
            }
        }
    }
    Ok(v)
}

fn genre_artists(c: &Connection, genre: &str) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT a.name FROM effective_genres eg JOIN artists a ON a.id = eg.entity_id
         LEFT JOIN (SELECT ta.artist_id, SUM(COALESCE(ts.play_count, 0)) AS plays FROM track_artists ta JOIN track_stats ts ON ts.track_id = ta.track_id GROUP BY ta.artist_id) p ON p.artist_id = a.id
         WHERE eg.entity_type = 'artist' AND eg.genre_id = ?1 ORDER BY COALESCE(p.plays, 0) DESC, eg.weight DESC LIMIT 3",
    )?;
    Ok(st.query_map([genre], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

pub fn list(c: &Connection) -> Result<Vec<MixSummary>> {
    let tracks: i64 = c.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))?;
    if tracks < 10 {
        return Ok(vec![]);
    }
    let seed = util::day_seed();
    let since = time::now_ms() - 60 * time::DAY;
    let mut out = Vec::new();

    let genres = top_genres(c, since, 4)?;
    for (id, name) in genres.iter().take(3) {
        let (covers, color) = covers_for_genre(c, id, seed)?;
        let who = genre_artists(c, id)?;
        out.push(MixSummary {
            id: format!("genre:{id}"),
            title: format!("{name} mix"),
            subtitle: if who.is_empty() { format!("A mix of {name}") } else { format!("With {}", list_names(&who)) },
            request: request(vec![Seed { kind: SeedKind::Genre, id: id.clone() }], RadioPreset::Balanced, seed),
            covers,
            color,
        });
    }

    let artists = top_artists(c, since, 6)?;
    for a in artists.iter().take(2) {
        let similar: Vec<String> = super::profile::similar_in_library(c, a, 3)?.into_iter().map(|x| x.0).collect();
        let mut cover_src = vec![a.clone()];
        cover_src.extend(similar.iter().cloned());
        let (covers, color) = covers_for_artists(c, &cover_src, seed)?;
        let name = names(c, std::slice::from_ref(a))?.pop().unwrap_or_default();
        let sim_names = names(c, &similar)?;
        out.push(MixSummary {
            id: format!("artist:{a}"),
            title: format!("{name} radio"),
            subtitle: if sim_names.is_empty() { format!("{name} and similar artists") } else { format!("{name}, {}", list_names(&sim_names)) },
            request: request(vec![Seed { kind: SeedKind::Artist, id: a.clone() }], RadioPreset::Balanced, seed),
            covers,
            color,
        });
    }

    if !artists.is_empty() {
        let seeds: Vec<Seed> = artists.iter().take(5).map(|a| Seed { kind: SeedKind::Artist, id: a.clone() }).collect();
        let (covers, color) = covers_for_artists(c, &artists, seed ^ 0x5eed)?;
        out.push(MixSummary {
            id: "discovery".into(),
            title: "Discovery mix".into(),
            subtitle: "Rarely played tracks and new additions close to your taste".into(),
            request: request(seeds.clone(), RadioPreset::Discovery, seed),
            covers,
            color,
        });
        let (covers, color) = covers_for_artists(c, &artists, seed ^ 0xdee9)?;
        out.push(MixSummary {
            id: "deep-cuts".into(),
            title: "Deep cuts".into(),
            subtitle: format!("Album tracks from {}", list_names(&names(c, &artists[..artists.len().min(3)])?)),
            request: request(seeds.clone(), RadioPreset::DeepCuts, seed),
            covers,
            color,
        });
        let (covers, color) = covers_for_artists(c, &artists, seed ^ 0xfa11)?;
        out.push(MixSummary {
            id: "familiar".into(),
            title: "On repeat".into(),
            subtitle: "Your favourites and what you play most".into(),
            request: request(seeds, RadioPreset::Familiar, seed),
            covers,
            color,
        });
    }
    Ok(out)
}
