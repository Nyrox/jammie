//! Explainable radio: gather candidates around a seed profile, score each one as
//! `Σ weight × feature`, filter, then sample with bounded randomness. Every track carries
//! the reasons that put it there; the response also explains what was filtered and why.

use std::collections::{HashMap, HashSet};

use jammie_api::*;
use jammie_core::db::util::Params;
use jammie_core::{Result, text, time};
use rusqlite::{Connection, OptionalExtension};

use super::genre_vec::{self, Lookup};
use super::profile::{self, Profile};
use crate::library::summary;
use crate::search::query::GenreIndex;
use crate::util;

pub const DEFAULT_SIZE: u32 = 50;
pub const MAX_SIZE: u32 = 500;
const MAX_CANDIDATES: usize = 4000;
/// For genre seeds: the minimum `genre_vec::fit`. A seed genre that is only a minor tag on a
/// track (a crowd tag, an artist's side-genre) does not make it part of that genre.
pub const GENRE_FIT_MIN: f32 = 0.45;
/// For other radios: tracks whose genres barely touch the profile's are left out, unless
/// they are by a seed artist.
pub const GENRE_COSINE_MIN: f32 = 0.15;

/// Feature values for one library track (all in -1..1, mostly 0..1).
#[derive(Debug, Default)]
struct Features {
    genre: (f32, String),
    same_artist: (f32, String),
    similar_artist: (f32, String),
    co_listen: (f32, String),
    tags: (f32, String),
    rating: (f32, String),
    popularity: (f32, String),
    freshness: (f32, String),
    era: (f32, String),
    novelty: (f32, String),
}

impl Features {
    fn score(&self, w: &RadioWeights) -> (f32, Vec<Reason>) {
        let items = [
            ("genre", w.genre, &self.genre),
            ("same_artist", w.same_artist, &self.same_artist),
            ("similar_artist", w.similar_artist, &self.similar_artist),
            ("co_listen", w.co_listen, &self.co_listen),
            ("tags", w.tags, &self.tags),
            ("rating", w.rating, &self.rating),
            ("popularity", w.popularity, &self.popularity),
            ("freshness", w.freshness, &self.freshness),
            ("era", w.era, &self.era),
            ("novelty", w.novelty, &self.novelty),
        ];
        let mut total = 0.0;
        let mut reasons = Vec::new();
        for (feature, weight, (value, label)) in items {
            let contribution = weight * value;
            total += contribution;
            if contribution.abs() >= 0.01 && !label.is_empty() {
                reasons.push(Reason { feature: feature.into(), label: label.clone(), contribution, value: *value });
            }
        }
        reasons.sort_by(|a, b| b.contribution.abs().total_cmp(&a.contribution.abs()));
        (total, reasons)
    }
}

#[derive(Debug)]
struct Cand {
    id: String,
    song_group: String,
    artists: Vec<String>,
    track_rating: Option<i64>,
    track_loved: bool,
    album_rating: Option<i64>,
    album_loved: bool,
    year: Option<i32>,
    added_at: i64,
    plays: i64,
    skips: i64,
    last_played: Option<i64>,
    album_id: String,
}

pub struct Filtered(HashMap<&'static str, i32>);

impl Filtered {
    fn new() -> Self {
        Filtered(HashMap::new())
    }
    fn add(&mut self, reason: &'static str) {
        *self.0.entry(reason).or_default() += 1;
    }
    fn into_api(self) -> Vec<FilterCount> {
        let mut v: Vec<FilterCount> = self.0.into_iter().map(|(r, n)| FilterCount { reason: r.to_string(), count: n }).collect();
        v.sort_by(|a, b| b.count.cmp(&a.count));
        v
    }
}

/// Everything the async part of radio generation needs after the DB pass.
pub struct LocalRadio {
    pub title: String,
    pub tracks: Vec<RadioTrack>,
    pub profile: SeedProfile,
    pub weights: RadioWeights,
    pub candidates: i32,
    pub filtered: Vec<FilterCount>,
    /// Similar artists that are not in the library (name, score, why) for remote suggestions.
    pub remote_artists: Vec<(String, f32, String)>,
    /// The radio's own artists (name, affinity 1..0.3): their songs you're missing.
    pub anchor_artists: Vec<(String, f32)>,
    /// Names of the genre seeds.
    pub seed_genres: Vec<String>,
    pub random_seed: i64,
}

fn rowid_order(seed: i64) -> String {
    // Deterministic pseudo-random order for a given seed (SQLite's random() is not seedable).
    let k = (seed.rem_euclid(999_983)) + 7;
    format!("((t.rowid * {k}) % 1000003)")
}

fn ids_query(c: &Connection, sql: &str, ps: &Params) -> Result<Vec<String>> {
    let mut st = c.prepare(sql)?;
    let v = st.query_map(&ps.as_params()[..], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// Seed tracks + the most played tracks of seed artists: anchors for co-listening.
fn anchors(c: &Connection, p: &Profile) -> Result<Vec<String>> {
    let mut out = p.seed_tracks.clone();
    if !p.seed_artists.is_empty() {
        let mut ps = Params::new();
        let list = ps.push_list(p.seed_artists.iter().cloned());
        out.extend(ids_query(
            c,
            &format!(
                "SELECT ta.track_id FROM track_artists ta JOIN track_stats ts ON ts.track_id = ta.track_id
                 WHERE ta.artist_id IN ({list}) AND ta.role = 'main' AND ts.play_count > 0 ORDER BY ts.play_count DESC LIMIT 40"
            ),
            &ps,
        )?);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// track id → number of listening sessions (same device, ±45 min) shared with anchors.
fn co_listen(c: &Connection, anchors: &[String]) -> Result<HashMap<String, i64>> {
    if anchors.is_empty() {
        return Ok(HashMap::new());
    }
    let mut ps = Params::new();
    let list = ps.push_list(anchors.iter().cloned());
    let window = 45 * time::MINUTE;
    let sql = format!(
        "SELECT p2.track_id, COUNT(DISTINCT p1.id) FROM plays p1
         JOIN plays p2 ON p2.device_id IS p1.device_id AND p2.started_at BETWEEN p1.started_at - {window} AND p1.started_at + {window}
         WHERE p1.track_id IN ({list}) AND p2.track_id IS NOT NULL AND p2.track_id NOT IN ({list}) AND p1.imported_from IS NULL
         GROUP BY p2.track_id ORDER BY 2 DESC LIMIT 400"
    );
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map(&ps.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn gather(c: &Connection, p: &Profile, co: &HashMap<String, i64>, seed: i64) -> Result<Vec<String>> {
    let order = rowid_order(seed);
    let mut set: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |v: Vec<String>, set: &mut Vec<String>| {
        for id in v {
            if seen.insert(id.clone()) {
                set.push(id);
            }
        }
    };
    if !p.seed_artists.is_empty() {
        let mut ps = Params::new();
        let list = ps.push_list(p.seed_artists.iter().cloned());
        push(ids_query(
            c,
            &format!("SELECT t.id FROM track_artists ta JOIN tracks t ON t.id = ta.track_id WHERE ta.artist_id IN ({list}) ORDER BY {order} LIMIT 800"),
            &ps,
        )?, &mut set);
    }
    if !p.similar_artists.is_empty() {
        let mut sim: Vec<(&String, &(f32, String))> = p.similar_artists.iter().collect();
        sim.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        let mut ps = Params::new();
        let list = ps.push_list(sim.into_iter().take(40).map(|(id, _)| id.clone()));
        push(ids_query(
            c,
            &format!(
                "SELECT t.id FROM track_artists ta JOIN tracks t ON t.id = ta.track_id WHERE ta.artist_id IN ({list}) AND ta.role = 'main' ORDER BY {order} LIMIT 1200"
            ),
            &ps,
        )?, &mut set);
    }
    // Genre neighbourhood. Genre seeds: every track whose track, album or main artist carries a
    // seed genre, strongest first (fit is checked precisely later). Otherwise the strongest
    // profile genres.
    if let Some(req) = &p.required_genres {
        let mut ps = Params::new();
        let list = ps.push_list(req.keys().cloned());
        push(ids_query(
            c,
            &format!(
                "WITH g AS (SELECT entity_type AS et, entity_id AS id, MAX(weight) AS w FROM effective_genres WHERE genre_id IN ({list}) GROUP BY entity_type, entity_id),
                      ar AS (SELECT ta.track_id, MAX(g.w) AS w FROM track_artists ta JOIN g ON g.et = 'artist' AND g.id = ta.artist_id WHERE ta.role = 'main' GROUP BY ta.track_id)
                 SELECT t.id FROM tracks t
                 LEFT JOIN g ga ON ga.et = 'album' AND ga.id = t.album_id
                 LEFT JOIN g gt ON gt.et = 'track' AND gt.id = t.id
                 LEFT JOIN ar ON ar.track_id = t.id
                 WHERE ga.w IS NOT NULL OR gt.w IS NOT NULL OR ar.w IS NOT NULL
                 ORDER BY MAX(COALESCE(ga.w, 0), COALESCE(gt.w, 0), COALESCE(ar.w, 0)) >= {GENRE_FIT_MIN} DESC, {order} LIMIT {MAX_CANDIDATES}"
            ),
            &ps,
        )?, &mut set);
    } else {
        let mut g: Vec<(&String, &f32)> = p.genres.iter().collect();
        g.sort_by(|a, b| b.1.total_cmp(a.1));
        let genre_ids: Vec<String> = g.into_iter().filter(|(_, w)| **w >= 0.3).take(10).map(|(id, _)| id.clone()).collect();
        if !genre_ids.is_empty() {
            let mut ps = Params::new();
            let list = ps.push_list(genre_ids.iter().cloned());
            push(ids_query(
                c,
                &format!(
                    "SELECT t.id FROM tracks t WHERE t.album_id IN (SELECT entity_id FROM effective_genres WHERE entity_type = 'album' AND genre_id IN ({list}))
                        OR t.id IN (SELECT entity_id FROM effective_genres WHERE entity_type = 'track' AND genre_id IN ({list}))
                     ORDER BY {order} LIMIT 2000"
                ),
                &ps,
            )?, &mut set);
        }
    }
    if !p.tags.is_empty() {
        let mut ps = Params::new();
        let list = ps.push_list(p.tags.keys().cloned());
        push(ids_query(
            c,
            &format!(
                "SELECT t.id FROM tracks t WHERE t.id IN (SELECT entity_id FROM entity_tags WHERE entity_type = 'track' AND tag_id IN ({list}))
                    OR t.album_id IN (SELECT entity_id FROM entity_tags WHERE entity_type = 'album' AND tag_id IN ({list}))
                    OR t.id IN (SELECT ta.track_id FROM track_artists ta JOIN entity_tags et ON et.entity_type = 'artist' AND et.entity_id = ta.artist_id WHERE et.tag_id IN ({list}))
                 ORDER BY {order} LIMIT 800"
            ),
            &ps,
        )?, &mut set);
    }
    push(co.keys().cloned().collect(), &mut set);
    if set.len() < 100 && p.required_genres.is_none() {
        // Thin profile (fresh library, no metadata yet): widen with the rest of the library.
        let ps = Params::new();
        push(ids_query(c, &format!("SELECT t.id FROM tracks t ORDER BY {order} LIMIT 600"), &ps)?, &mut set);
    }
    set.truncate(MAX_CANDIDATES);
    Ok(set)
}

fn load_cands(c: &Connection, ids: &[String]) -> Result<Vec<Cand>> {
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(900) {
        let mut ps = Params::new();
        let list = ps.push_list(chunk.iter().cloned());
        let mut st = c.prepare(&format!(
            "SELECT t.id, t.song_group, t.rating, t.loved_at IS NOT NULL, a.rating, a.loved_at IS NOT NULL, a.year, t.added_at,
                    COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0), COALESCE(ts.skip_count, 0), ts.last_played_at, t.album_id
             FROM tracks t JOIN albums a ON a.id = t.album_id LEFT JOIN track_stats ts ON ts.track_id = t.id
             WHERE t.id IN ({list})"
        ))?;
        let rows = st.query_map(&ps.as_params()[..], |r| {
            Ok(Cand {
                id: r.get(0)?,
                song_group: r.get(1)?,
                artists: vec![],
                track_rating: r.get(2)?,
                track_loved: r.get(3)?,
                album_rating: r.get(4)?,
                album_loved: r.get(5)?,
                year: r.get(6)?,
                added_at: r.get(7)?,
                plays: r.get(8)?,
                skips: r.get(9)?,
                last_played: r.get(10)?,
                album_id: r.get(11)?,
            })
        })?;
        for r in rows {
            out.push(r?);
        }
        let mut st = c.prepare(&format!("SELECT track_id, artist_id FROM track_artists WHERE role = 'main' AND track_id IN ({list}) ORDER BY position"))?;
        let mut arts: HashMap<String, Vec<String>> = HashMap::new();
        for r in st.query_map(&ps.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (t, a) = r?;
            arts.entry(t).or_default().push(a);
        }
        for cand in out.iter_mut() {
            if let Some(a) = arts.remove(&cand.id) {
                cand.artists = a;
            }
        }
    }
    Ok(out)
}

fn tag_sets(c: &Connection, cands: &[Cand], wanted: &HashMap<String, f32>) -> Result<HashMap<String, HashSet<String>>> {
    let mut out: HashMap<String, HashSet<String>> = HashMap::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    let mut ps = Params::new();
    let tags = ps.push_list(wanted.keys().cloned());
    let mut st = c.prepare(&format!("SELECT entity_type, entity_id, tag_id FROM entity_tags WHERE tag_id IN ({tags})"))?;
    let mut by_entity: HashMap<(String, String), Vec<String>> = HashMap::new();
    for r in st.query_map(&ps.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
        let (et, id, tag) = r?;
        by_entity.entry((et, id)).or_default().push(tag);
    }
    for cand in cands {
        let mut s = HashSet::new();
        for key in [("track".to_string(), cand.id.clone()), ("album".to_string(), cand.album_id.clone())] {
            if let Some(t) = by_entity.get(&key) {
                s.extend(t.iter().cloned());
            }
        }
        for a in &cand.artists {
            if let Some(t) = by_entity.get(&("artist".to_string(), a.clone())) {
                s.extend(t.iter().cloned());
            }
        }
        if !s.is_empty() {
            out.insert(cand.id.clone(), s);
        }
    }
    Ok(out)
}

fn cosine(a: &HashMap<String, f32>, b: &HashMap<String, f32>) -> (f32, Vec<(String, f32)>) {
    let mut dot = 0.0;
    let mut shared = Vec::new();
    for (g, wa) in a {
        if let Some(wb) = b.get(g) {
            dot += wa * wb;
            shared.push((g.clone(), wa.min(*wb)));
        }
    }
    let na: f32 = a.values().map(|v| v * v).sum::<f32>().sqrt();
    let nb: f32 = b.values().map(|v| v * v).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        return (0.0, vec![]);
    }
    shared.sort_by(|x, y| y.1.total_cmp(&x.1));
    (dot / (na * nb), shared)
}

pub fn ago(ms: i64) -> String {
    let h = ms / time::HOUR;
    match h {
        i64::MIN..=1 => "just now".into(),
        2..=47 => format!("{h} hours ago"),
        48..=335 => format!("{} days ago", h / 24),
        336..=1439 => format!("{} weeks ago", h / 168),
        1440..=17519 => format!("{} months ago", h / 720),
        _ => format!("{} years ago", h / 8760),
    }
}

fn stars(r: i64) -> String {
    let full = r / 2;
    let half = r % 2 == 1;
    format!("{}{}", "★".repeat(full as usize), if half { "½" } else { "" })
}

/// The preset in effect: the requested one, else `Genre` when any seed is a genre, else `Balanced`.
pub fn preset_for(req: &RadioRequest) -> RadioPreset {
    req.preset.unwrap_or_else(|| if req.seeds.iter().any(|s| s.kind == SeedKind::Genre) { RadioPreset::Genre } else { RadioPreset::Balanced })
}

/// Resolve the effective weights for a request.
pub fn weights_for(req: &RadioRequest) -> RadioWeights {
    let mut w = req.weights.clone().unwrap_or_else(|| super::preset_weights(preset_for(req)));
    for v in [
        &mut w.genre,
        &mut w.same_artist,
        &mut w.similar_artist,
        &mut w.co_listen,
        &mut w.tags,
        &mut w.rating,
        &mut w.popularity,
        &mut w.freshness,
        &mut w.era,
        &mut w.novelty,
    ] {
        if !v.is_finite() {
            *v = 0.0;
        }
        *v = v.clamp(-2.0, 2.0);
    }
    w
}

pub fn title_for(labels: &[String], preset: Option<RadioPreset>) -> String {
    let base = match labels.len() {
        0 => "Library".to_string(),
        1..=3 => labels.join(" + "),
        n => format!("{} + {} more", labels[..2].join(" + "), n - 2),
    };
    match preset {
        Some(RadioPreset::Discovery) => format!("{base}: discovery"),
        Some(RadioPreset::DeepCuts) => format!("{base}: deep cuts"),
        Some(RadioPreset::Familiar) => format!("{base}: familiar"),
        Some(RadioPreset::Genre) if labels.len() == 1 => format!("{base} mix"),
        _ => format!("{base} radio"),
    }
}

/// Build the library part of a radio. Pure DB work (run inside `db.read`).
pub fn local(c: &Connection, req: &RadioRequest) -> Result<LocalRadio> {
    local_with(c, req, &HashMap::new())
}

/// `local`, favouring library tracks similar to the radio's songs: track id → (similarity, why).
/// With no seeds, the radio is only those.
pub fn local_with(c: &Connection, req: &RadioRequest, similar: &HashMap<String, (f32, String)>) -> Result<LocalRadio> {
    let gi = GenreIndex::load(c)?;
    let weights = weights_for(req);
    let size = req.size.unwrap_or(DEFAULT_SIZE).clamp(1, MAX_SIZE) as usize;
    let random_seed = req.random_seed.unwrap_or_else(|| time::now_ms());
    let variety = req.variety.unwrap_or(0.3).clamp(0.0, 1.0);
    let avoid_ms = req.avoid_recent_hours.unwrap_or(6) as i64 * time::HOUR;
    let max_per_artist = req.max_per_artist.map(|v| v.max(1) as usize).unwrap_or_else(|| (3 * size).div_ceil(50).max(2));

    let p = profile::build(c, &req.seeds, &gi)?;
    let api_profile = profile::to_api(c, &p, &gi)?;
    let anchor = anchors(c, &p)?;
    let co = co_listen(c, &anchor)?;
    let mut ids = if req.seeds.is_empty() { vec![] } else { gather(c, &p, &co, random_seed)? };
    for id in similar.keys() {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    let years = (req.year_from, req.year_to);
    if !req.seeds.is_empty() && (years.0.is_some() || years.1.is_some()) {
        // A decade radio: that decade's library, not only what's near the seeds.
        let mut ps = Params::new();
        let lo = ps.push(years.0.unwrap_or(0));
        let hi = ps.push(years.1.unwrap_or(9999));
        for id in ids_query(c, &format!("SELECT t.id FROM tracks t JOIN albums a ON a.id = t.album_id WHERE a.year BETWEEN {lo} AND {hi} ORDER BY {} LIMIT 800", rowid_order(random_seed)), &ps)? {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let candidates = ids.len() as i32;
    let cands = load_cands(c, &ids)?;
    let genres = {
        let album_ids: Vec<String> = cands.iter().map(|c| c.album_id.clone()).collect();
        let artist_ids: Vec<String> = cands.iter().filter_map(|c| c.artists.first().cloned()).collect();
        Lookup::load(c, &gi, &ids, &album_ids, &artist_ids)?
    };
    let tags = tag_sets(c, &cands, &p.tags)?;
    let tag_names: HashMap<String, String> = {
        let mut st = c.prepare("SELECT id, name FROM tags")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
    };
    let artist_names: HashMap<String, String> = {
        let mut all: Vec<String> = p.seed_artists.iter().cloned().collect();
        all.sort();
        let mut ps = Params::new();
        let list = ps.push_list(all);
        if ps.is_empty() {
            HashMap::new()
        } else {
            let mut st = c.prepare(&format!("SELECT id, name FROM artists WHERE id IN ({list})"))?;
            st.query_map(&ps.as_params()[..], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
        }
    };

    let excluded: HashSet<&str> = req.exclude_track_ids.iter().map(String::as_str).collect();
    // Other versions (remasters, live cuts, compilation copies) of excluded tracks are left out too.
    let excluded_groups: HashSet<String> = if excluded.is_empty() {
        HashSet::new()
    } else {
        let mut ps = Params::new();
        let list = ps.push_list(excluded.iter().map(|s| s.to_string()));
        ids_query(c, &format!("SELECT DISTINCT song_group FROM tracks WHERE id IN ({list})"), &ps)?.into_iter().collect()
    };
    let now = time::now_ms();
    let mut filtered = Filtered::new();
    let mut scored: Vec<(f32, Cand, Vec<Reason>)> = Vec::new();
    let required = p.required_genres.as_ref();

    for cand in cands {
        if excluded.contains(cand.id.as_str()) {
            filtered.add("already queued");
            continue;
        }
        if excluded_groups.contains(&cand.song_group) {
            filtered.add("another version of a queued track");
            continue;
        }
        if p.seed_tracks.contains(&cand.id) {
            continue; // seeds are added separately
        }
        if p.seed_song_groups.contains(&cand.song_group) {
            filtered.add("another version of a seed track");
            continue;
        }
        if years.0.is_some() || years.1.is_some() {
            let inside = cand.year.is_some_and(|y| years.0.is_none_or(|a| y >= a) && years.1.is_none_or(|b| y <= b));
            if !inside {
                filtered.add("outside the years");
                continue;
            }
        }
        let similar_song = similar.get(&cand.id);
        if let Some(lp) = cand.last_played
            && now - lp < avoid_ms
        {
            filtered.add("played recently");
            continue;
        }
        let rating = cand.track_rating.or(cand.album_rating);
        if rating.is_some_and(|r| r > 0 && r <= 3) && !cand.track_loved {
            filtered.add("rated low");
            continue;
        }
        if cand.skips >= 3 && cand.skips * 2 > cand.plays + cand.skips && !cand.track_loved {
            filtered.add("usually skipped");
            continue;
        }
        let gv = genres.resolve(Some(&cand.id), Some(&cand.album_id), cand.artists.first().map(String::as_str));
        let by_seed_artist = cand.artists.iter().any(|a| p.seed_artists.contains(a));

        let mut f = Features::default();
        if let Some(req) = required {
            // Genre seeds: the feature is how firmly the track belongs to the seed genre.
            let Some((fit, g)) = gv.as_ref().and_then(|v| genre_vec::fit(&v.genres, req)) else {
                filtered.add("outside the seed genre");
                continue;
            };
            if fit < GENRE_FIT_MIN {
                filtered.add("seed genre is only a minor genre");
                continue;
            }
            let basis = gv.as_ref().map(|v| v.basis.label()).unwrap_or_default();
            f.genre = (fit, format!("{} ({basis})", gi.name(&g).unwrap_or(&g)));
        } else if let Some(v) = &gv {
            let (sim, shared) = cosine(&genre_vec::expand(&v.genres, &gi), &p.genres);
            if !p.genres.is_empty() && sim < GENRE_COSINE_MIN && !by_seed_artist && similar_song.is_none() {
                filtered.add("different genre from the seeds");
                continue;
            }
            if sim > 0.0 {
                let names: Vec<&str> = shared.iter().take(3).filter_map(|(g, _)| gi.name(g)).collect();
                f.genre = (sim, if names.is_empty() { String::new() } else { format!("Shares {}", names.join(", ")) });
            }
        }
        if let Some(a) = cand.artists.iter().find(|a| p.seed_artists.contains(*a)) {
            let name = artist_names.get(a).map(String::as_str).unwrap_or("a seed artist");
            f.same_artist = (1.0, format!("By {name}"));
        }
        if let Some((sc, why)) = cand
            .artists
            .iter()
            .filter_map(|a| p.similar_artists.get(a))
            .max_by(|a, b| a.0.total_cmp(&b.0))
        {
            f.similar_artist = (*sc, why.clone());
        }
        // A song similar to the radio's songs counts as much as a similar artist's, or more.
        if let Some((sc, why)) = similar_song
            && *sc >= f.similar_artist.0
        {
            f.similar_artist = (sc.max(0.5), why.clone());
        }
        if let Some(n) = co.get(&cand.id) {
            let v = *n as f32 / (*n as f32 + 2.0);
            f.co_listen = (v, format!("Played alongside the seeds {n}×"));
        }
        if let Some(ts) = tags.get(&cand.id) {
            let names: Vec<&str> = ts.iter().filter_map(|t| tag_names.get(t).map(String::as_str)).collect();
            let v = (ts.len() as f32 / p.tags.len().min(3) as f32).min(1.0);
            f.tags = (v, format!("Tagged {}", names.join(", ")));
        }
        if cand.track_loved || cand.album_loved {
            f.rating = (1.0, if cand.track_loved { "Loved".into() } else { "From a loved album".into() });
        } else if let Some(r) = cand.track_rating {
            f.rating = (((r as f32) - 5.0) / 5.0, format!("Rated {}", stars(r)));
        } else if let Some(r) = cand.album_rating {
            f.rating = (((r as f32) - 5.0) / 5.0 * 0.8, format!("Album rated {}", stars(r)));
        }
        if cand.plays > 0 {
            f.popularity = (cand.plays as f32 / (cand.plays as f32 + 5.0), format!("Played {}×", cand.plays));
        }
        if let Some(lp) = cand.last_played {
            let h = ((now - lp).max(0) / time::HOUR) as f32;
            f.freshness = (1.0 - (-h / 336.0).exp(), format!("Last played {}", ago(now - lp)));
        }
        if let (Some((lo, hi)), Some(y)) = (p.era, cand.year) {
            let dist = if y < lo { lo - y } else if y > hi { y - hi } else { 0 };
            let v = (-(dist as f32) / 6.0).exp();
            f.era = (v, if dist == 0 { format!("From {y}, the seeds' era") } else { format!("From {y}") });
        }
        let added_days = (now - cand.added_at) / time::DAY;
        if cand.plays == 0 {
            f.novelty = (1.0, if added_days <= 30 { format!("Added {} and never played", ago(now - cand.added_at)) } else { "Never played".into() });
        } else {
            let mut v = 1.0 / (1.0 + cand.plays as f32);
            let mut label = format!("Only played {}×", cand.plays);
            if added_days <= 30 {
                let recent = 0.8 * (1.0 - added_days as f32 / 30.0);
                if recent > v {
                    v = recent;
                    label = format!("Added {}", ago(now - cand.added_at));
                }
            }
            f.novelty = (v, label);
        }

        let (score, reasons) = f.score(&weights);
        if score <= 0.0 {
            filtered.add("score too low");
            continue;
        }
        scored.push((score, cand, reasons));
    }

    // Bounded randomness: each candidate may lose up to `variety` of its score.
    let mut keyed: Vec<(f32, usize)> = scored
        .iter()
        .enumerate()
        .map(|(i, (s, c, _))| (s * (1.0 - variety * util::unit_rand(random_seed, &c.id) as f32), i))
        .collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut per_artist: HashMap<String, usize> = HashMap::new();
    let mut groups: HashSet<String> = HashSet::new();
    let mut picked: Vec<usize> = Vec::new();
    for (_, i) in keyed {
        if picked.len() >= size {
            break;
        }
        let cand = &scored[i].1;
        if !groups.insert(cand.song_group.clone()) {
            filtered.add("duplicate song");
            continue;
        }
        let main = cand.artists.first().cloned().unwrap_or_default();
        let n = per_artist.entry(main).or_default();
        if *n >= max_per_artist {
            filtered.add("artist limit reached");
            continue;
        }
        *n += 1;
        picked.push(i);
    }

    // Spread artists out: avoid the same main artist twice in a row when possible.
    let mut ordered: Vec<usize> = Vec::with_capacity(picked.len());
    let mut pool = picked;
    while !pool.is_empty() {
        let last: Vec<&str> = ordered.iter().rev().take(2).map(|i| scored[*i].1.artists.first().map(String::as_str).unwrap_or("")).collect();
        let pos = pool
            .iter()
            .position(|i| !last.contains(&scored[*i].1.artists.first().map(String::as_str).unwrap_or("")))
            .unwrap_or(0);
        ordered.push(pool.remove(pos));
    }

    let mut out_ids: Vec<String> = Vec::new();
    let mut meta: Vec<(f32, Vec<Reason>)> = Vec::new();
    // A single-track seed starts its own radio unless the client already has it queued.
    if req.seeds.len() == 1 && req.seeds[0].kind == SeedKind::Track && !excluded.contains(req.seeds[0].id.as_str()) && !p.seed_tracks.is_empty() {
        out_ids.push(req.seeds[0].id.clone());
        meta.push((0.0, vec![Reason { feature: "seed".into(), label: "Seed track".into(), contribution: 0.0, value: 1.0 }]));
    }
    for i in &ordered {
        out_ids.push(scored[*i].1.id.clone());
        meta.push((scored[*i].0, scored[*i].2.clone()));
    }
    let summaries = summary::track_summaries(c, &out_ids)?;
    let mut by_id: HashMap<String, TrackSummary> = summaries.into_iter().map(|t| (t.id.clone(), t)).collect();
    let tracks: Vec<RadioTrack> = out_ids
        .iter()
        .zip(meta)
        .filter_map(|(id, (score, reasons))| by_id.remove(id).map(|t| RadioTrack { track: Some(t), remote: None, score, reasons }))
        .collect();

    // Similar artists outside the library, for optional remote suggestions: those of the seed
    // artists, or, for seeds without artists (genres, tags), of the artists this radio picked most.
    let mut remote_artists = Vec::new();
    let anchors: Vec<String> = if !p.seed_artists.is_empty() {
        p.seed_artists.iter().cloned().collect()
    } else {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for a in tracks.iter().filter_map(|t| t.track.as_ref()).flat_map(|t| t.artists.iter().filter_map(|a| a.id.as_deref())) {
            *count.entry(a).or_default() += 1;
        }
        let mut by_count: Vec<(&str, usize)> = count.into_iter().collect();
        by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        by_count.into_iter().take(6).map(|(a, _)| a.to_string()).collect()
    };
    let mut anchor_artists = Vec::new();
    if discovery_share(req) > 0.0 && !anchors.is_empty() {
        let mut ps = Params::new();
        let list = ps.push_list(anchors.iter().cloned());
        let mut st = c.prepare(&format!(
            "SELECT s.other_name, MAX(s.score), a.name FROM artist_similarity s JOIN artists a ON a.id = s.artist_id
             WHERE s.artist_id IN ({list}) AND s.other_artist_id IS NULL
             GROUP BY jm_match_key(s.other_name) ORDER BY 2 DESC LIMIT 30"
        ))?;
        let blocked = super::blocked::Blocked::load(c)?;
        // Similarity rows can predate an artist joining the library: leave out anyone you have.
        let mine: HashSet<String> = {
            let mut st = c.prepare("SELECT a.name FROM artists a WHERE EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = a.id)")?;
            st.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?.iter().map(|n| text::compact_artist_key(n)).collect()
        };
        for r in st.query_map(&ps.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32, r.get::<_, String>(2)?)))? {
            let (name, score, of) = r?;
            if !mine.contains(&text::compact_artist_key(&name)) && !blocked.artist(&name) {
                remote_artists.push((name, score, format!("Similar to {of} ({:.0}%), not in your library", score * 100.0)));
            }
        }
        let n = anchors.len().max(1) as f32;
        for (i, id) in anchors.iter().enumerate() {
            if let Some(name) = c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get::<_, String>(0)).optional()? {
                anchor_artists.push((name, 1.0 - 0.7 * i as f32 / n));
            }
        }
    }

    Ok(LocalRadio {
        title: title_for(&p.labels, req.preset),
        tracks,
        profile: api_profile,
        weights,
        candidates,
        filtered: filtered.into_api(),
        remote_artists,
        anchor_artists,
        seed_genres: req.seeds.iter().filter(|s| s.kind == SeedKind::Genre).filter_map(|s| gi.name(&s.id).map(str::to_string)).collect(),
        random_seed,
    })
}

/// Share of a radio for music you don't have (0..=0.5): `discovery`, else 1/6 with
/// `include_remote`, else none.
pub fn discovery_share(req: &RadioRequest) -> f32 {
    // Music you don't have has no year to filter by.
    if req.year_from.is_some() || req.year_to.is_some() {
        return 0.0;
    }
    match req.discovery {
        Some(d) if d.is_finite() => d.clamp(0.0, 0.5),
        _ if req.include_remote.unwrap_or(false) => 1.0 / 6.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_identical_is_one() {
        let a: HashMap<String, f32> = [("rock".to_string(), 1.0), ("pop".to_string(), 0.5)].into();
        let (v, shared) = cosine(&a, &a);
        assert!((v - 1.0).abs() < 1e-5);
        assert_eq!(shared[0].0, "rock");
    }

    #[test]
    fn cosine_disjoint_is_zero() {
        let a: HashMap<String, f32> = [("rock".to_string(), 1.0)].into();
        let b: HashMap<String, f32> = [("jazz".to_string(), 1.0)].into();
        assert_eq!(cosine(&a, &b).0, 0.0);
    }

    #[test]
    fn features_score_and_reasons() {
        let mut f = Features::default();
        f.genre = (0.5, "Shares rock".into());
        f.popularity = (0.5, "Played 5×".into());
        let mut w = super::super::preset_weights(RadioPreset::DeepCuts);
        w.genre = 1.0;
        let (s, reasons) = f.score(&w);
        assert!((s - (0.5 + 0.5 * w.popularity)).abs() < 1e-5);
        assert_eq!(reasons.len(), 2);
        assert!(reasons.iter().any(|r| r.feature == "popularity" && r.contribution < 0.0));
    }

    #[test]
    fn ago_labels() {
        assert_eq!(ago(3 * time::DAY), "3 days ago");
        assert_eq!(ago(5 * time::HOUR), "5 hours ago");
        assert_eq!(ago(400 * time::DAY), "13 months ago");
        assert_eq!(ago(800 * time::DAY), "2 years ago");
    }

    #[test]
    fn titles() {
        assert_eq!(title_for(&["Shoegaze".into()], None), "Shoegaze radio");
        assert_eq!(title_for(&["A".into(), "B".into(), "C".into(), "D".into()], Some(RadioPreset::Discovery)), "A + B + 2 more: discovery");
    }
}
