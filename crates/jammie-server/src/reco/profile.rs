//! Seed profiles: what a radio "is about", built from its seeds (artists, albums, tracks,
//! genres, tags, playlists). Everything here is plain data the UI can show.

use std::collections::{HashMap, HashSet};

use jammie_api::*;
use jammie_core::Result;
use jammie_core::db::util::Params;
use rusqlite::{Connection, OptionalExtension, params};

use super::genre_vec;
use crate::search::query::GenreIndex;

#[derive(Debug, Default, Clone)]
pub struct Profile {
    pub labels: Vec<String>,
    /// genre id → weight (0..1), already expanded with ancestors at half weight.
    pub genres: HashMap<String, f32>,
    /// Seed artists (weight 1).
    pub seed_artists: HashSet<String>,
    /// Similar artists in the library: id → (score 0..1, explanation).
    pub similar_artists: HashMap<String, (f32, String)>,
    pub tags: HashMap<String, f32>,
    pub era: Option<(i32, i32)>,
    pub seed_tracks: Vec<String>,
    pub seed_song_groups: HashSet<String>,
    /// Genres given as seeds and their sub-genres: id → levels below the seed. Candidates
    /// must carry one of them firmly (see `genre_vec::fit`).
    pub required_genres: Option<HashMap<String, u32>>,
}

fn add(map: &mut HashMap<String, f32>, k: &str, w: f32) {
    let e = map.entry(k.to_string()).or_insert(0.0);
    *e = e.max(w);
}

/// Seed genres from the most precise source (your edits, RateYourMusic, then merged).
fn seed_genres(c: &Connection, gi: &GenreIndex, track: Option<&str>, album: Option<&str>, artist: Option<&str>) -> Result<Vec<(String, f32)>> {
    Ok(genre_vec::single(c, gi, track, album, artist)?.map(|v| v.genres.into_iter().collect()).unwrap_or_default())
}

fn first_main_artist(c: &Connection, table: &str, col: &str, id: &str) -> Result<Option<String>> {
    Ok(c.query_row(&format!("SELECT artist_id FROM {table} WHERE {col} = ?1 AND role = 'main' ORDER BY position LIMIT 1"), [id], |r| r.get(0))
        .optional()?)
}

fn entity_tags(c: &Connection, et: &str, id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare_cached("SELECT tag_id FROM entity_tags WHERE entity_type = ?1 AND entity_id = ?2")?;
    Ok(st.query_map(params![et, id], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

fn widen_era(era: &mut Option<(i32, i32)>, year: Option<i32>, pad: i32) {
    if let Some(y) = year {
        *era = Some(match *era {
            None => (y - pad, y + pad),
            Some((a, b)) => (a.min(y - pad), b.max(y + pad)),
        });
    }
}

/// Library artists similar to `artist_id` with scores (external similarity + co-occurrence).
pub fn similar_in_library(c: &Connection, artist_id: &str, limit: usize) -> Result<Vec<(String, f32, String)>> {
    let mut st = c.prepare_cached(
        "SELECT s.other_artist_id, MAX(s.score), group_concat(DISTINCT s.source) FROM artist_similarity s
         WHERE s.artist_id = ?1 AND s.other_artist_id IS NOT NULL AND s.other_artist_id != ?1
         GROUP BY s.other_artist_id ORDER BY MAX(s.score) DESC LIMIT ?2",
    )?;
    let mut out: Vec<(String, f32, String)> = st
        .query_map(params![artist_id, limit as i64], |r| Ok((r.get(0)?, r.get::<_, f64>(1)? as f32, r.get::<_, String>(2)?)))?
        .collect::<Result<_, _>>()?;
    // Reverse edges (B lists A as similar) count too.
    let mut st = c.prepare_cached(
        "SELECT s.artist_id, MAX(s.score) * 0.9 FROM artist_similarity s WHERE s.other_artist_id = ?1 AND s.artist_id != ?1
         GROUP BY s.artist_id ORDER BY 2 DESC LIMIT ?2",
    )?;
    for row in st.query_map(params![artist_id, limit as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32)))? {
        let (id, sc) = row?;
        if !out.iter().any(|(o, _, _)| *o == id) {
            out.push((id, sc, "lastfm".into()));
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(limit);
    Ok(out)
}

fn artist_name(c: &Connection, id: &str) -> Result<String> {
    Ok(c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get(0)).optional()?.unwrap_or_default())
}

fn add_artist_seed(c: &Connection, gi: &GenreIndex, p: &mut Profile, artist_id: &str, weight: f32) -> Result<()> {
    p.seed_artists.insert(artist_id.to_string());
    for (g, w) in seed_genres(c, gi, None, None, Some(artist_id))? {
        add(&mut p.genres, &g, w * weight);
    }
    for t in entity_tags(c, "artist", artist_id)? {
        add(&mut p.tags, &t, weight);
    }
    let name = artist_name(c, artist_id)?;
    for (other, score, source) in similar_in_library(c, artist_id, 40)? {
        let e = p.similar_artists.entry(other).or_insert((0.0, String::new()));
        if score * weight > e.0 {
            *e = (score * weight, format!("similar to {name} ({source} {:.0}%)", score * 100.0));
        }
    }
    let (lo, hi): (Option<i32>, Option<i32>) = c.query_row(
        "SELECT MIN(a.year), MAX(a.year) FROM album_artists aa JOIN albums a ON a.id = aa.album_id WHERE aa.artist_id = ?1 AND aa.role = 'main'",
        [artist_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    widen_era(&mut p.era, lo, 3);
    widen_era(&mut p.era, hi, 3);
    Ok(())
}

fn add_album_seed(c: &Connection, gi: &GenreIndex, p: &mut Profile, album_id: &str) -> Result<()> {
    let main = first_main_artist(c, "album_artists", "album_id", album_id)?;
    for (g, w) in seed_genres(c, gi, None, Some(album_id), main.as_deref())? {
        add(&mut p.genres, &g, w);
    }
    for t in entity_tags(c, "album", album_id)? {
        add(&mut p.tags, &t, 1.0);
    }
    let mut st = c.prepare_cached("SELECT artist_id FROM album_artists WHERE album_id = ?1 AND role = 'main'")?;
    let artists: Vec<String> = st.query_map([album_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for a in artists {
        add_artist_seed(c, gi, p, &a, 0.8)?;
    }
    let year: Option<i32> = c.query_row("SELECT year FROM albums WHERE id = ?1", [album_id], |r| r.get(0)).optional()?.flatten();
    widen_era(&mut p.era, year, 4);
    Ok(())
}

fn add_track_seed(c: &Connection, gi: &GenreIndex, p: &mut Profile, track_id: &str) -> Result<()> {
    let row: Option<(String, String)> =
        c.query_row("SELECT album_id, song_group FROM tracks WHERE id = ?1", [track_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((album_id, sg)) = row else { return Ok(()) };
    p.seed_tracks.push(track_id.to_string());
    p.seed_song_groups.insert(sg);
    let main = first_main_artist(c, "track_artists", "track_id", track_id)?;
    for (g, w) in seed_genres(c, gi, Some(track_id), Some(&album_id), main.as_deref())? {
        add(&mut p.genres, &g, w);
    }
    for t in entity_tags(c, "track", track_id)?.into_iter().chain(entity_tags(c, "album", &album_id)?) {
        add(&mut p.tags, &t, 1.0);
    }
    let mut st = c.prepare_cached("SELECT artist_id FROM track_artists WHERE track_id = ?1 AND role = 'main'")?;
    let artists: Vec<String> = st.query_map([track_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for a in artists {
        add_artist_seed(c, gi, p, &a, 0.9)?;
    }
    let year: Option<i32> = c.query_row("SELECT year FROM albums WHERE id = ?1", [&album_id], |r| r.get(0)).optional()?.flatten();
    widen_era(&mut p.era, year, 4);
    Ok(())
}

/// Expand profile genres with ancestors (half weight) so "shoegaze" also likes "dream pop"'s
/// parent context, and normalise to max 1.
fn expand(p: &mut Profile, gi: &GenreIndex) {
    let base: Vec<(String, f32)> = p.genres.iter().map(|(k, v)| (k.clone(), *v)).collect();
    for (g, w) in base {
        for (depth, anc) in gi.ancestors(&g).into_iter().enumerate() {
            add(&mut p.genres, &anc, w * 0.5f32.powi(depth as i32 + 1));
        }
    }
    let max = p.genres.values().cloned().fold(0.0f32, f32::max);
    if max > 0.0 {
        for v in p.genres.values_mut() {
            *v /= max;
        }
    }
}

pub fn build(c: &Connection, seeds: &[Seed], gi: &GenreIndex) -> Result<Profile> {
    let mut p = Profile::default();
    for s in seeds {
        match s.kind {
            SeedKind::Artist => {
                p.labels.push(artist_name(c, &s.id)?);
                add_artist_seed(c, gi, &mut p, &s.id, 1.0)?;
            }
            SeedKind::Album => {
                let t: Option<String> = c.query_row("SELECT title FROM albums WHERE id = ?1", [&s.id], |r| r.get(0)).optional()?;
                p.labels.push(t.unwrap_or_default());
                add_album_seed(c, gi, &mut p, &s.id)?;
            }
            SeedKind::Track => {
                let t: Option<String> = c.query_row("SELECT title FROM tracks WHERE id = ?1", [&s.id], |r| r.get(0)).optional()?;
                p.labels.push(t.unwrap_or_default());
                add_track_seed(c, gi, &mut p, &s.id)?;
            }
            SeedKind::Genre => {
                let ids = gi.resolve(&s.id);
                p.labels.push(gi.name(&s.id).map(str::to_string).unwrap_or_else(|| s.id.clone()));
                let set: HashSet<&String> = ids.iter().collect();
                let req = p.required_genres.get_or_insert_with(HashMap::new);
                for g in &ids {
                    // Levels below the seed = ancestors that are themselves in the seed's subtree.
                    let depth = gi.ancestors(g).iter().take_while(|a| set.contains(a)).count() as u32;
                    let e = req.entry(g.clone()).or_insert(depth);
                    *e = (*e).min(depth);
                }
                add(&mut p.genres, &s.id, 1.0);
                for g in ids {
                    add(&mut p.genres, &g, 0.8);
                }
            }
            SeedKind::Tag => {
                let n: Option<String> = c.query_row("SELECT name FROM tags WHERE id = ?1", [&s.id], |r| r.get(0)).optional()?;
                p.labels.push(n.unwrap_or_default());
                add(&mut p.tags, &s.id, 1.0);
                // Learn genres from tagged items.
                let mut st = c.prepare(
                    "SELECT eg.genre_id, AVG(eg.weight) FROM entity_tags et JOIN effective_genres eg
                       ON eg.entity_type = CASE et.entity_type WHEN 'track' THEN 'album' ELSE et.entity_type END
                      AND eg.entity_id = CASE et.entity_type WHEN 'track' THEN (SELECT album_id FROM tracks WHERE id = et.entity_id) ELSE et.entity_id END
                     WHERE et.tag_id = ?1 GROUP BY eg.genre_id ORDER BY 2 DESC LIMIT 10",
                )?;
                for row in st.query_map([&s.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32)))? {
                    let (g, w) = row?;
                    add(&mut p.genres, &g, w * 0.6);
                }
            }
            SeedKind::Playlist => {
                let n: Option<String> = c.query_row("SELECT name FROM playlists WHERE id = ?1", [&s.id], |r| r.get(0)).optional()?;
                p.labels.push(n.unwrap_or_default());
                let mut st = c.prepare("SELECT track_id FROM playlist_items WHERE playlist_id = ?1 AND track_id IS NOT NULL ORDER BY random() LIMIT 25")?;
                let tracks: Vec<String> = st.query_map([&s.id], |r| r.get(0))?.collect::<Result<_, _>>()?;
                for t in tracks {
                    add_track_seed(c, gi, &mut p, &t)?;
                }
            }
        }
    }
    expand(&mut p, gi);
    for a in &p.seed_artists {
        p.similar_artists.remove(a);
    }
    Ok(p)
}

/// API view of a profile.
pub fn to_api(c: &Connection, p: &Profile, gi: &GenreIndex) -> Result<SeedProfile> {
    let mut genres: Vec<GenreWeight> = p
        .genres
        .iter()
        .map(|(id, w)| GenreWeight { id: id.clone(), name: gi.name(id).unwrap_or(id).to_string(), weight: *w, sources: vec![] })
        .collect();
    genres.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    genres.truncate(12);
    let mut artists: Vec<WeightedArtist> = Vec::new();
    for a in &p.seed_artists {
        artists.push(WeightedArtist { artist: ArtistRef { id: Some(a.clone()), name: artist_name(c, a)? }, weight: 1.0, why: "seed".into() });
    }
    let mut sim: Vec<(&String, &(f32, String))> = p.similar_artists.iter().collect();
    sim.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    for (id, (w, why)) in sim.into_iter().take(15) {
        artists.push(WeightedArtist { artist: ArtistRef { id: Some(id.clone()), name: artist_name(c, id)? }, weight: *w, why: why.clone() });
    }
    let mut tags = Vec::new();
    if !p.tags.is_empty() {
        let mut ps = Params::new();
        let list = ps.push_list(p.tags.keys().cloned());
        let mut st = c.prepare(&format!("SELECT id, name, color FROM tags WHERE id IN ({list})"))?;
        tags = st.query_map(&ps.as_params()[..], |r| Ok(TagRef { id: r.get(0)?, name: r.get(1)?, color: r.get(2)? }))?.collect::<Result<_, _>>()?;
    }
    Ok(SeedProfile {
        labels: p.labels.clone(),
        genres,
        artists,
        tags,
        era: p.era.map(|(from, to)| YearRange { from, to }),
    })
}
