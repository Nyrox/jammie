//! Home-screen mixes: pre-built radio requests derived from recent listening. A mix is just a
//! `RadioRequest` with a title, so playing it goes through the same explainable engine.

use std::collections::HashMap;

use jammie_api::*;
use jammie_core::db::util::Params;
use jammie_core::{Result, time};
use rusqlite::{Connection, OptionalExtension, params};

use super::genre_vec::{self, Lookup};
use super::radio;
use crate::search::query::GenreIndex;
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

fn covers_for_albums(c: &Connection, albums: &[String], seed: i64) -> Result<(Vec<String>, Option<String>)> {
    let mut rows: Vec<(String, Option<String>, String)> = vec![];
    for chunk in albums.chunks(900) {
        let mut ps = Params::new();
        let list = ps.push_list(chunk.iter().cloned());
        let mut st = c.prepare(&format!("SELECT cover_hash, cover_color, id FROM albums WHERE id IN ({list}) AND cover_hash IS NOT NULL"))?;
        for r in st.query_map(&ps.as_params()[..], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
            rows.push(r?);
        }
    }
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
        variety: Some(if preset == RadioPreset::Genre { 0.3 } else { 0.4 }),
        // Music you don't have too; "On repeat" is about your favourites.
        discovery: match preset {
            RadioPreset::Familiar => None,
            RadioPreset::Discovery => Some(0.3),
            _ => Some(0.2),
        },
        ..Default::default()
    }
}

/// Top artists by plays in the window (falls back to all-time and then library size).
pub(crate) fn top_artists(c: &Connection, since: i64, limit: usize) -> Result<Vec<String>> {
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

/// A genre mix needs at least this many library tracks that firmly fit the genre.
const MIN_GENRE_MIX_TRACKS: i64 = 25;
/// Prefer a sub-genre over its parent when it holds at least this share of the parent's listening.
const PREFER_SUBGENRE_SHARE: f32 = 0.4;

/// A genre chosen for a mix, with the albums that firmly fit it (covers, subtitle).
struct GenrePick {
    id: String,
    name: String,
    albums: Vec<String>,
}

/// Genres for mixes: what you listen to (last 60 days, plus a little library composition so
/// a quiet period still works), using each album's most precise genres (your edits, then
/// RateYourMusic; see `genre_vec`). Specific genres win: umbrella genres ("Rock",
/// "Electronic") never become mixes, a sub-genre with enough of its parent's listening replaces
/// the parent, and two picks are never ancestor and descendant.
fn top_genres(c: &Connection, since: i64, limit: usize) -> Result<Vec<GenrePick>> {
    let gi = GenreIndex::load(c)?;
    // album → (listening weight, tracks, first main artist)
    let mut albums: HashMap<String, (f32, i64, Option<String>)> = HashMap::new();
    {
        let mut st = c.prepare(
            "SELECT a.id, COUNT(t.id), (SELECT artist_id FROM album_artists WHERE album_id = a.id AND role = 'main' ORDER BY position LIMIT 1)
             FROM albums a JOIN tracks t ON t.album_id = a.id GROUP BY a.id",
        )?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)))? {
            let (id, n, artist) = r?;
            albums.insert(id, (0.02 * n as f32, n, artist));
        }
        let mut st = c.prepare("SELECT album_id, SUM(completed) + 0.3 * COUNT(*) FROM plays WHERE started_at >= ?1 AND album_id IS NOT NULL GROUP BY album_id")?;
        for r in st.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32)))? {
            let (id, w) = r?;
            if let Some(a) = albums.get_mut(&id) {
                a.0 += w;
            }
        }
    }
    let ids: Vec<String> = albums.keys().cloned().collect();
    let artists: Vec<String> = albums.values().filter_map(|a| a.2.clone()).collect();
    let lookup = Lookup::load(c, &gi, &[], &ids, &artists)?;

    // Credit each album's genres, and its genres' ancestors when the album firmly fits them too.
    let mut score: HashMap<String, f32> = HashMap::new();
    let mut tracks: HashMap<String, i64> = HashMap::new();
    let mut fitting: HashMap<String, Vec<(f32, String)>> = HashMap::new();
    for (id, (listen, n, artist)) in &albums {
        let Some(v) = lookup.resolve(None, Some(id), artist.as_deref()) else { continue };
        let mut credit: HashMap<String, f32> = HashMap::new();
        for (g, w) in &v.genres {
            let e = credit.entry(g.clone()).or_insert(0.0);
            *e = e.max(*w);
            for (d, anc) in gi.ancestors(g).into_iter().enumerate() {
                let e = credit.entry(anc).or_insert(0.0);
                *e = e.max(w * genre_vec::SUBGENRE_DECAY.powi(d as i32 + 1));
            }
        }
        for (g, w) in credit {
            if w < radio::GENRE_FIT_MIN {
                continue;
            }
            *score.entry(g.clone()).or_default() += listen * w;
            *tracks.entry(g.clone()).or_default() += n;
            fitting.entry(g).or_default().push((listen * w, id.clone()));
        }
    }

    let eligible = |g: &str| !gi.is_umbrella(g) && tracks.get(g).copied().unwrap_or(0) >= MIN_GENRE_MIX_TRACKS && gi.name(g).is_some();
    let related = |a: &str, b: &str| a == b || gi.ancestors(a).iter().any(|x| x == b) || gi.ancestors(b).iter().any(|x| x == a);
    let mut ranked: Vec<(&String, &f32)> = score.iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(a.1).then_with(|| a.0.cmp(b.0)));

    let mut picked: Vec<String> = vec![];
    for (g, sc) in &ranked {
        if picked.len() >= limit {
            break;
        }
        // Walk down to the most specific sub-genre that still carries enough of the listening.
        let mut cur = (*g).clone();
        loop {
            let best = ranked
                .iter()
                .filter(|(d, s)| **s >= PREFER_SUBGENRE_SHARE * **sc && gi.parent(d) == Some(cur.as_str()) && eligible(d))
                .max_by(|a, b| a.1.total_cmp(b.1));
            match best {
                Some((d, _)) => cur = (*d).clone(),
                None => break,
            }
        }
        if eligible(&cur) && !picked.iter().any(|p| related(p, &cur)) {
            picked.push(cur);
        }
    }

    Ok(picked
        .into_iter()
        .map(|id| {
            let mut albums = fitting.remove(&id).unwrap_or_default();
            albums.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            GenrePick { name: gi.name(&id).unwrap_or(&id).to_string(), id, albums: albums.into_iter().take(40).map(|a| a.1).collect() }
        })
        .collect())
}

/// The most played main artists of the albums that fit a genre.
fn genre_artists(c: &Connection, albums: &[String]) -> Result<Vec<String>> {
    if albums.is_empty() {
        return Ok(vec![]);
    }
    let mut ps = Params::new();
    let list = ps.push_list(albums.iter().cloned());
    let mut st = c.prepare(&format!(
        "SELECT ar.name FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id
         JOIN tracks t ON t.album_id = aa.album_id LEFT JOIN track_stats ts ON ts.track_id = t.id
         WHERE aa.album_id IN ({list}) AND aa.role = 'main'
         GROUP BY ar.id ORDER BY SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) DESC, COUNT(*) DESC LIMIT 3"
    ))?;
    Ok(st.query_map(&ps.as_params()[..], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

pub fn list(c: &Connection) -> Result<Vec<MixSummary>> {
    let tracks: i64 = c.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))?;
    if tracks < 10 {
        return Ok(vec![]);
    }
    let seed = util::day_seed();
    let since = time::now_ms() - 60 * time::DAY;
    let mut out = Vec::new();

    let genres = top_genres(c, since, 8)?;
    for g in &genres {
        let (covers, color) = covers_for_albums(c, &g.albums, seed)?;
        let who = genre_artists(c, &g.albums)?;
        let GenrePick { id, name, .. } = g;
        out.push(MixSummary {
            id: format!("genre:{id}"),
            title: format!("{name} mix"),
            subtitle: if who.is_empty() { format!("A mix of {name}") } else { format!("With {}", list_names(&who)) },
            request: request(vec![Seed { kind: SeedKind::Genre, id: id.clone() }], RadioPreset::Genre, seed),
            covers,
            color,
        });
    }

    let artists = top_artists(c, since, 12)?;
    for a in artists.iter().take(6) {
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
            subtitle: format!("With {}", list_names(&names(c, &artists[..artists.len().min(3)])?)),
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
            subtitle: format!("{} and more", list_names(&names(c, &artists[..artists.len().min(3)])?)),
            request: request(seeds, RadioPreset::Familiar, seed),
            covers,
            color,
        });
    }

    // New music in the genres you play most.
    for g in genres.iter().take(4) {
        let (covers, color) = covers_for_albums(c, &g.albums, seed ^ 0x9e1)?;
        let mut req = request(vec![Seed { kind: SeedKind::Genre, id: g.id.clone() }], RadioPreset::Discovery, seed);
        req.discovery = Some(0.5);
        out.push(MixSummary {
            id: format!("genre-new:{}", g.id),
            title: format!("New {}", g.name.to_lowercase()),
            subtitle: format!("{} you don't have yet", g.name),
            request: req,
            covers,
            color,
        });
    }

    // Your other favourites: a discovery mix from the artists after the top five.
    if artists.len() > 7 {
        let rest = &artists[5..];
        let seeds: Vec<Seed> = rest.iter().take(5).map(|a| Seed { kind: SeedKind::Artist, id: a.clone() }).collect();
        let (covers, color) = covers_for_artists(c, rest, seed ^ 0xd15c2)?;
        let mut req = request(seeds, RadioPreset::Discovery, seed ^ 2);
        req.discovery = Some(0.5);
        out.push(MixSummary {
            id: "discovery-2".into(),
            title: "Discovery mix 2".into(),
            subtitle: format!("With {}", list_names(&names(c, &rest[..rest.len().min(3)])?)),
            request: req,
            covers,
            color,
        });
    }

    // Throwback: artists you played a lot, but not lately.
    let throwback: Vec<String> = {
        let mut st = c.prepare(
            "SELECT ta.artist_id FROM track_artists ta JOIN track_stats ts ON ts.track_id = ta.track_id WHERE ta.role = 'main'
             GROUP BY ta.artist_id
             HAVING SUM(ts.play_count + ts.imported_plays) >= 10 AND MAX(COALESCE(ts.last_played_at, 0)) < ?1
             ORDER BY SUM(ts.play_count + ts.imported_plays) DESC LIMIT 8",
        )?;
        st.query_map([since], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    if throwback.len() >= 2 {
        let seeds: Vec<Seed> = throwback.iter().take(6).map(|a| Seed { kind: SeedKind::Artist, id: a.clone() }).collect();
        let (covers, color) = covers_for_artists(c, &throwback, seed ^ 0x7b)?;
        let mut req = request(seeds, RadioPreset::Familiar, seed);
        req.avoid_recent_hours = Some(24 * 30);
        out.push(MixSummary {
            id: "throwback".into(),
            title: "Throwback".into(),
            subtitle: format!("{} and more", list_names(&names(c, &throwback[..throwback.len().min(3)])?)),
            request: req,
            covers,
            color,
        });
    }

    // Decades: the ones the library and your listening lean on, from their most played artists.
    let decades: Vec<i32> = {
        let mut st = c.prepare(
            "SELECT (a.year / 10) * 10 AS d FROM tracks t JOIN albums a ON a.id = t.album_id LEFT JOIN track_stats ts ON ts.track_id = t.id
             WHERE a.year >= 1940 GROUP BY d HAVING COUNT(*) >= 40
             ORDER BY SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) + 0.2 * COUNT(*) DESC LIMIT 5",
        )?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for d in decades {
        let who: Vec<String> = {
            let mut st = c.prepare(
                "SELECT ta.artist_id FROM tracks t JOIN albums a ON a.id = t.album_id JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'main'
                 LEFT JOIN track_stats ts ON ts.track_id = t.id
                 WHERE a.year BETWEEN ?1 AND ?2 GROUP BY ta.artist_id
                 ORDER BY SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) DESC, COUNT(*) DESC LIMIT 8",
            )?;
            st.query_map(params![d, d + 9], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        if who.is_empty() {
            continue;
        }
        let seeds: Vec<Seed> = who.iter().take(6).map(|a| Seed { kind: SeedKind::Artist, id: a.clone() }).collect();
        let (covers, color) = covers_for_artists(c, &who, seed ^ d as i64)?;
        let mut req = request(seeds, RadioPreset::Balanced, seed);
        req.year_from = Some(d);
        req.year_to = Some(d + 9);
        req.discovery = None;
        // Seeds only point the way: the decade is what matters.
        req.max_per_artist = Some(4);
        out.push(MixSummary {
            id: format!("decade:{d}"),
            title: format!("{}s mix", if d >= 2000 { d.to_string() } else { format!("{:02}", d % 100) }),
            subtitle: format!("With {}", list_names(&names(c, &who[..who.len().min(3)])?)),
            request: req,
            covers,
            color,
        });
    }

    // Recently added: the artists of albums added in the last month.
    let fresh: Vec<String> = {
        let mut st = c.prepare(
            "SELECT aa.artist_id FROM albums a JOIN album_artists aa ON aa.album_id = a.id AND aa.role = 'main'
             WHERE a.added_at >= ?1 GROUP BY aa.artist_id ORDER BY MAX(a.added_at) DESC LIMIT 8",
        )?;
        st.query_map([time::now_ms() - 30 * time::DAY], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    if fresh.len() >= 2 {
        let seeds: Vec<Seed> = fresh.iter().take(6).map(|a| Seed { kind: SeedKind::Artist, id: a.clone() }).collect();
        let (covers, color) = covers_for_artists(c, &fresh, seed ^ 0xadd)?;
        out.push(MixSummary {
            id: "recently-added".into(),
            title: "Fresh finds".into(),
            subtitle: format!("{} and more", list_names(&names(c, &fresh[..fresh.len().min(3)])?)),
            request: request(seeds, RadioPreset::Balanced, seed),
            covers,
            color,
        });
    }
    Ok(out)
}
