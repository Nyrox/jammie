//! Genre taxonomy, per-source genre assignments and the effective-genre merge.
//!
//! Every source (`rym`, `musicbrainz`, `discogs`, `lastfm`, `file`, …) writes its own rows into
//! `entity_genres`. `recompute` merges them into `effective_genres` using fixed, documented
//! source weights. A `user` assignment replaces everything else.

use std::collections::HashMap;

use jammie_api::{GenreDetail, GenreNode, GenreRef, GenreWeight};
use jammie_core::{Error, Result, text, time};
use jammie_metadata::genres as taxonomy;
use rusqlite::{Connection, OptionalExtension, params};

/// How much each source is trusted. RYM's curated genres are the most precise; free-form
/// file tags and Last.fm crowd tags the least.
pub const SOURCE_WEIGHTS: &[(&str, f32)] = &[
    ("user", 1.0),
    ("rym", 1.0),
    ("musicbrainz", 0.75),
    ("discogs", 0.65),
    ("bandcamp", 0.6),
    ("spotify", 0.5),
    ("lastfm", 0.45),
    ("jellyfin", 0.4),
    ("file", 0.4),
];

fn source_weight(s: &str) -> f32 {
    SOURCE_WEIGHTS.iter().find(|(k, _)| *k == s).map(|(_, w)| *w).unwrap_or(0.3)
}

/// Insert the built-in taxonomy (idempotent; user edits to built-in genres are kept).
pub fn seed_builtin(c: &Connection) -> Result<usize> {
    let have: i64 = c.query_row("SELECT COUNT(*) FROM genres WHERE builtin = 1", [], |r| r.get(0))?;
    let defs = taxonomy::builtin();
    if have as usize >= defs.len() {
        return Ok(0);
    }
    let now = time::now_ms();
    let mut n = 0;
    // Parents first so the FK is satisfied.
    let mut pending: Vec<&taxonomy::GenreDef> = defs.iter().collect();
    let mut inserted: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut guard = 0;
    while !pending.is_empty() && guard < 64 {
        guard += 1;
        pending.retain(|d| {
            let ready = d.parent.map(|p| inserted.contains(p) || !defs.iter().any(|x| x.slug == p)).unwrap_or(true);
            if !ready {
                return true;
            }
            let _ = c.execute(
                "INSERT OR IGNORE INTO genres (id, name, parent_id, builtin, created_at) VALUES (?1, ?2, ?3, 1, ?4)",
                params![d.slug, d.name, d.parent, now],
            );
            inserted.insert(d.slug);
            n += 1;
            false
        });
    }
    let mut st = c.prepare("INSERT OR IGNORE INTO genre_aliases (alias, genre_id) VALUES (?1, ?2)")?;
    for d in defs {
        st.execute(params![taxonomy::genre_key(d.name), d.slug])?;
        for a in d.aliases {
            st.execute(params![taxonomy::genre_key(a), d.slug])?;
        }
    }
    Ok(n)
}

/// Map a raw genre/tag string to a genre id. Built-in taxonomy first, then user genres and
/// aliases. Unknown strings create a new root genre when `create_unknown` (curated sources such
/// as MusicBrainz genres, RYM, the user) and are dropped otherwise (crowd tags).
pub fn resolve(c: &Connection, raw: &str, create_unknown: bool) -> Result<Option<String>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    if let Some(def) = taxonomy::canonicalize(raw) {
        // Make sure it exists (the user may have deleted it).
        let exists: Option<String> = c.query_row("SELECT id FROM genres WHERE id = ?1", [def.slug], |r| r.get(0)).optional()?;
        if exists.is_some() {
            return Ok(Some(def.slug.to_string()));
        }
    }
    let key = taxonomy::genre_key(raw);
    let slug = text::slug(raw);
    if let Some(id) = c
        .query_row(
            "SELECT id FROM genres WHERE id = ?1 UNION ALL SELECT genre_id FROM genre_aliases WHERE alias = ?2 LIMIT 1",
            params![slug, key],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(id));
    }
    if !create_unknown || taxonomy::is_junk_tag(raw) || slug.is_empty() {
        return Ok(None);
    }
    let name = taxonomy::display_name(raw);
    c.execute(
        "INSERT OR IGNORE INTO genres (id, name, parent_id, builtin, created_at) VALUES (?1, ?2, NULL, 0, ?3)",
        params![slug, name, time::now_ms()],
    )?;
    c.execute("INSERT OR IGNORE INTO genre_aliases (alias, genre_id) VALUES (?1, ?2)", params![key, slug])?;
    Ok(Some(slug))
}

/// Replace one source's genre assignment for an entity and recompute the effective genres.
/// `items` = (raw name, weight 0..1, primary?).
pub fn set_source(c: &Connection, et: &str, id: &str, source: &str, items: &[(String, f32, bool)], create_unknown: bool) -> Result<()> {
    c.execute("DELETE FROM entity_genres WHERE entity_type = ?1 AND entity_id = ?2 AND source = ?3", params![et, id, source])?;
    let mut best: HashMap<String, (f32, bool)> = HashMap::new();
    for (raw, w, primary) in items {
        if let Some(g) = resolve(c, raw, create_unknown)? {
            let e = best.entry(g).or_insert((0.0, false));
            e.0 = e.0.max(*w);
            e.1 |= *primary;
        }
    }
    for (g, (w, primary)) in best {
        c.execute(
            "INSERT OR REPLACE INTO entity_genres (entity_type, entity_id, genre_id, source, weight, is_primary) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![et, id, g, source, w.clamp(0.0, 1.0) as f64, primary as i64],
        )?;
    }
    recompute(c, et, id)
}

/// Turn crowd tags with counts (Last.fm, MusicBrainz tags) into weighted genre items.
pub fn weighted_from_counts(tags: &[(String, u32)], max_items: usize) -> Vec<(String, f32, bool)> {
    let max = tags.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1) as f32;
    let mut out: Vec<(String, f32, bool)> = tags
        .iter()
        .filter(|(t, _)| !taxonomy::is_junk_tag(t))
        .map(|(t, n)| (t.clone(), (*n as f32 / max).clamp(0.05, 1.0), false))
        .filter(|(_, w, _)| *w >= 0.1)
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(max_items);
    out
}

/// Merge all sources into `effective_genres` for one entity.
pub fn recompute(c: &Connection, et: &str, id: &str) -> Result<()> {
    let mut st = c.prepare_cached(
        "SELECT genre_id, source, weight, is_primary FROM entity_genres WHERE entity_type = ?1 AND entity_id = ?2",
    )?;
    let rows: Vec<(String, String, f64, bool)> = st
        .query_map(params![et, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)))?
        .collect::<Result<_, _>>()?;
    let user: Vec<&(String, String, f64, bool)> = rows.iter().filter(|r| r.1 == "user").collect();
    let mut scores: HashMap<String, f32> = HashMap::new();
    if !user.is_empty() {
        for (g, _, w, _) in user {
            scores.insert(g.clone(), *w as f32);
        }
    } else {
        for (g, src, w, primary) in &rows {
            let boost = if *primary { 1.25 } else { 1.0 };
            *scores.entry(g.clone()).or_default() += source_weight(src) * (*w as f32) * boost;
        }
        let max = scores.values().cloned().fold(0.0f32, f32::max);
        if max > 0.0 {
            for v in scores.values_mut() {
                *v /= max;
            }
        }
        scores.retain(|_, v| *v >= 0.2);
    }
    let mut ranked: Vec<(String, f32)> = scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(10);

    // Only touch the table when something changed (avoids needless search reindexing).
    let mut st = c.prepare_cached("SELECT genre_id, weight FROM effective_genres WHERE entity_type = ?1 AND entity_id = ?2")?;
    let mut current: Vec<(String, f32)> =
        st.query_map(params![et, id], |r| Ok((r.get(0)?, r.get::<_, f64>(1)? as f32)))?.collect::<Result<_, _>>()?;
    current.sort_by(|a, b| b.1.total_cmp(&a.1));
    let same = current.len() == ranked.len()
        && current.iter().zip(&ranked).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 0.001);
    if same {
        return Ok(());
    }
    c.execute("DELETE FROM effective_genres WHERE entity_type = ?1 AND entity_id = ?2", params![et, id])?;
    for (g, w) in &ranked {
        c.execute(
            "INSERT INTO effective_genres (entity_type, entity_id, genre_id, weight) VALUES (?1, ?2, ?3, ?4)",
            params![et, id, g, *w as f64],
        )?;
    }
    let table = match et {
        "artist" => "artists",
        "album" => "albums",
        _ => "tracks",
    };
    c.execute(&format!("UPDATE {table} SET updated_at = ?1 WHERE id = ?2"), params![time::now_ms(), id])?;
    if et == "album" {
        // Artists without their own genre sources derive genres from their albums.
        let mut st = c.prepare_cached("SELECT artist_id FROM album_artists WHERE album_id = ?1 AND role = 'main'")?;
        let artists: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for a in artists {
            derive_artist(c, &a)?;
        }
    }
    Ok(())
}

/// Artist genres derived from the artist's albums (source `albums`), weighted by album count.
pub fn derive_artist(c: &Connection, artist_id: &str) -> Result<()> {
    let mut st = c.prepare_cached(
        "SELECT eg.genre_id, SUM(eg.weight), COUNT(DISTINCT aa.album_id) FROM album_artists aa
         JOIN effective_genres eg ON eg.entity_type = 'album' AND eg.entity_id = aa.album_id
         WHERE aa.artist_id = ?1 AND aa.role = 'main' GROUP BY eg.genre_id",
    )?;
    let rows: Vec<(String, f64)> = st.query_map([artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let max = rows.iter().map(|r| r.1).fold(0.0, f64::max);
    c.execute("DELETE FROM entity_genres WHERE entity_type = 'artist' AND entity_id = ?1 AND source = 'albums'", [artist_id])?;
    if max > 0.0 {
        let mut ranked = rows;
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (g, w) in ranked.into_iter().take(10) {
            c.execute(
                "INSERT OR REPLACE INTO entity_genres (entity_type, entity_id, genre_id, source, weight, is_primary) VALUES ('artist', ?1, ?2, 'albums', ?3, 0)",
                params![artist_id, g, w / max],
            )?;
        }
    }
    recompute(c, "artist", artist_id)
}

/// User override: replace all automatic genres (empty list removes the override).
pub fn set_user(c: &Connection, et: &str, id: &str, names: &[String]) -> Result<()> {
    let n = names.len().max(1) as f32;
    let items: Vec<(String, f32, bool)> =
        names.iter().enumerate().map(|(i, g)| (g.clone(), 1.0 - (i as f32 / n) * 0.5, i == 0)).collect();
    set_source(c, et, id, "user", &items, true)
}

fn node(c: &Connection, id: &str) -> Result<GenreNode> {
    c.query_row(
        "SELECT g.id, g.name, g.parent_id,
           (SELECT COUNT(*) FROM effective_genres WHERE genre_id = g.id AND entity_type = 'artist'),
           (SELECT COUNT(*) FROM effective_genres WHERE genre_id = g.id AND entity_type = 'album'),
           (SELECT COUNT(*) FROM effective_genres WHERE genre_id = g.id AND entity_type = 'track')
         FROM genres g WHERE g.id = ?1",
        [id],
        |r| {
            Ok(GenreNode {
                id: r.get(0)?,
                name: r.get(1)?,
                parent_id: r.get(2)?,
                artist_count: r.get(3)?,
                album_count: r.get(4)?,
                track_count: r.get(5)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| Error::not_found("genre"))
}

/// All genres in use (or every genre with `all`), with counts. Parents of used genres are
/// included so clients can render the tree.
pub fn list(c: &Connection, all: bool) -> Result<Vec<GenreNode>> {
    let mut st = c.prepare(
        "SELECT g.id, g.name, g.parent_id,
           COALESCE(SUM(eg.entity_type = 'artist'), 0), COALESCE(SUM(eg.entity_type = 'album'), 0), COALESCE(SUM(eg.entity_type = 'track'), 0)
         FROM genres g LEFT JOIN effective_genres eg ON eg.genre_id = g.id GROUP BY g.id",
    )?;
    let nodes: Vec<GenreNode> = st
        .query_map([], |r| {
            Ok(GenreNode {
                id: r.get(0)?,
                name: r.get(1)?,
                parent_id: r.get(2)?,
                artist_count: r.get(3)?,
                album_count: r.get(4)?,
                track_count: r.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    if all {
        return Ok(nodes);
    }
    let by_id: HashMap<&str, &GenreNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut keep: std::collections::HashSet<String> = std::collections::HashSet::new();
    for n in &nodes {
        if n.artist_count + n.album_count + n.track_count > 0 {
            let mut cur = Some(n.id.as_str());
            let mut guard = 0;
            while let Some(id) = cur {
                guard += 1;
                if !keep.insert(id.to_string()) || guard > 32 {
                    break;
                }
                cur = by_id.get(id).and_then(|x| x.parent_id.as_deref());
            }
        }
    }
    Ok(nodes.into_iter().filter(|n| keep.contains(&n.id)).collect())
}

pub fn detail(c: &Connection, id: &str) -> Result<GenreDetail> {
    let genre = node(c, id)?;
    let description: Option<String> = c.query_row("SELECT description FROM genres WHERE id = ?1", [id], |r| r.get(0))?;
    let mut ancestors = Vec::new();
    let mut cur = genre.parent_id.clone();
    let mut guard = 0;
    while let Some(p) = cur {
        guard += 1;
        if guard > 32 {
            break;
        }
        let row: Option<(String, Option<String>)> =
            c.query_row("SELECT name, parent_id FROM genres WHERE id = ?1", [&p], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((name, parent)) = row else { break };
        ancestors.insert(0, GenreRef { id: p, name });
        cur = parent;
    }
    let mut st = c.prepare("SELECT id FROM genres WHERE parent_id = ?1 ORDER BY name")?;
    let kid_ids: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut children = Vec::new();
    for k in kid_ids {
        children.push(node(c, &k)?);
    }
    // Co-occurring genres on albums.
    let mut st = c.prepare(
        "SELECT g.id, g.name, COUNT(*) AS n FROM effective_genres a
         JOIN effective_genres b ON b.entity_type = a.entity_type AND b.entity_id = a.entity_id AND b.genre_id != a.genre_id
         JOIN genres g ON g.id = b.genre_id
         WHERE a.genre_id = ?1 AND a.entity_type = 'album' GROUP BY g.id ORDER BY n DESC LIMIT 12",
    )?;
    let rel: Vec<(String, String, i64)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let max = rel.iter().map(|r| r.2).max().unwrap_or(1).max(1) as f32;
    let related = rel
        .into_iter()
        .map(|(id, name, n)| GenreWeight { id, name, weight: n as f32 / max, sources: vec!["co-occurrence".into()] })
        .collect();

    // Top entities in this genre or any sub-genre.
    let gi = crate::search::query::GenreIndex::load(c)?;
    let all_ids = gi.resolve(id);
    let mut p = jammie_core::db::util::Params::new();
    let list = p.push_list(all_ids);
    let score_artists = format!(
        "SELECT eg.entity_id FROM effective_genres eg
         LEFT JOIN (SELECT ta.artist_id AS aid, SUM(s.play_count + s.imported_plays) AS pc FROM track_artists ta JOIN track_stats s ON s.track_id = ta.track_id GROUP BY ta.artist_id) ps ON ps.aid = eg.entity_id
         WHERE eg.entity_type = 'artist' AND eg.genre_id IN ({list})
         GROUP BY eg.entity_id ORDER BY MAX(eg.weight) * (1.0 + COALESCE(MAX(ps.pc), 0) / (COALESCE(MAX(ps.pc), 0) + 10.0)) DESC LIMIT 24"
    );
    let score_albums = format!(
        "SELECT eg.entity_id FROM effective_genres eg
         LEFT JOIN (SELECT t.album_id AS aid, SUM(s.play_count + s.imported_plays) AS pc FROM tracks t JOIN track_stats s ON s.track_id = t.id GROUP BY t.album_id) ps ON ps.aid = eg.entity_id
         WHERE eg.entity_type = 'album' AND eg.genre_id IN ({list})
         GROUP BY eg.entity_id ORDER BY MAX(eg.weight) * (1.0 + COALESCE(MAX(ps.pc), 0) / (COALESCE(MAX(ps.pc), 0) + 10.0)) DESC LIMIT 24"
    );
    let score_tracks = format!(
        "SELECT t.id FROM tracks t LEFT JOIN track_stats s ON s.track_id = t.id
         WHERE t.album_id IN (SELECT entity_id FROM effective_genres WHERE entity_type = 'album' AND genre_id IN ({list}))
            OR t.id IN (SELECT entity_id FROM effective_genres WHERE entity_type = 'track' AND genre_id IN ({list}))
         ORDER BY COALESCE(s.play_count + s.imported_plays, 0) DESC, t.rating DESC LIMIT 30"
    );
    let ids_of = |sql: &str| -> Result<Vec<String>> {
        let mut st = c.prepare(sql)?;
        Ok(st.query_map(&p.as_params()[..], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
    };
    let top_artists = crate::library::summary::artist_summaries(c, &ids_of(&score_artists)?)?;
    let top_albums = crate::library::summary::album_summaries(c, &ids_of(&score_albums)?)?;
    let top_tracks = crate::library::summary::track_summaries(c, &ids_of(&score_tracks)?)?;
    Ok(GenreDetail { genre, description, ancestors, children, related, top_artists, top_albums, top_tracks })
}

pub fn create(c: &Connection, name: &str, parent: Option<&str>) -> Result<GenreNode> {
    let name = name.trim();
    let slug = text::slug(name);
    if slug.is_empty() {
        return Err(Error::invalid("genre name required"));
    }
    if let Some(p) = parent {
        node(c, p)?;
    }
    let n = c.execute(
        "INSERT OR IGNORE INTO genres (id, name, parent_id, builtin, created_at) VALUES (?1, ?2, ?3, 0, ?4)",
        params![slug, name, parent, time::now_ms()],
    )?;
    if n == 0 {
        return Err(Error::Conflict(format!("genre \"{name}\" already exists")));
    }
    c.execute("INSERT OR IGNORE INTO genre_aliases (alias, genre_id) VALUES (?1, ?2)", params![taxonomy::genre_key(name), slug])?;
    node(c, &slug)
}

pub fn update(c: &Connection, id: &str, name: Option<&str>, parent: Option<&str>, description: Option<&str>) -> Result<GenreNode> {
    node(c, id)?;
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        c.execute("UPDATE genres SET name = ?1 WHERE id = ?2", params![n, id])?;
        c.execute("INSERT OR IGNORE INTO genre_aliases (alias, genre_id) VALUES (?1, ?2)", params![taxonomy::genre_key(n), id])?;
    }
    if let Some(p) = parent {
        if p.is_empty() {
            c.execute("UPDATE genres SET parent_id = NULL WHERE id = ?1", [id])?;
        } else {
            node(c, p)?;
            // Refuse cycles.
            let mut cur = Some(p.to_string());
            let mut guard = 0;
            while let Some(x) = cur {
                if x == id || guard > 64 {
                    return Err(Error::invalid("a genre can't be its own ancestor"));
                }
                guard += 1;
                cur = c.query_row("SELECT parent_id FROM genres WHERE id = ?1", [&x], |r| r.get(0)).optional()?.flatten();
            }
            c.execute("UPDATE genres SET parent_id = ?1 WHERE id = ?2", params![p, id])?;
        }
    }
    if let Some(d) = description {
        c.execute("UPDATE genres SET description = NULLIF(?1, '') WHERE id = ?2", params![d, id])?;
    }
    // Entities in this genre changed representation (name) → reindex.
    c.execute(
        "INSERT OR IGNORE INTO search_dirty SELECT entity_type, entity_id FROM effective_genres WHERE genre_id = ?1",
        [id],
    )?;
    node(c, id)
}

/// Delete a genre; its children move up to its parent. Entities lose it.
pub fn delete(c: &Connection, id: &str) -> Result<()> {
    let g = node(c, id)?;
    c.execute("UPDATE genres SET parent_id = ?1 WHERE parent_id = ?2", params![g.parent_id, id])?;
    let mut st = c.prepare("SELECT DISTINCT entity_type, entity_id FROM entity_genres WHERE genre_id = ?1")?;
    let affected: Vec<(String, String)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    c.execute("DELETE FROM genres WHERE id = ?1", [id])?;
    for (et, eid) in affected {
        recompute(c, &et, &eid)?;
    }
    Ok(())
}

/// Merge genre `from` into `into` (assignments and aliases move).
pub fn merge(c: &Connection, into: &str, from: &[String]) -> Result<()> {
    node(c, into)?;
    for f in from {
        if f == into {
            continue;
        }
        let mut st = c.prepare("SELECT DISTINCT entity_type, entity_id FROM entity_genres WHERE genre_id = ?1")?;
        let affected: Vec<(String, String)> = st.query_map([f], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        c.execute(
            "INSERT OR IGNORE INTO entity_genres (entity_type, entity_id, genre_id, source, weight, is_primary)
             SELECT entity_type, entity_id, ?1, source, weight, is_primary FROM entity_genres WHERE genre_id = ?2",
            params![into, f],
        )?;
        c.execute("UPDATE genre_aliases SET genre_id = ?1 WHERE genre_id = ?2", params![into, f])?;
        let name: Option<String> = c.query_row("SELECT name FROM genres WHERE id = ?1", [f], |r| r.get(0)).optional()?;
        if let Some(n) = name {
            c.execute("INSERT OR IGNORE INTO genre_aliases (alias, genre_id) VALUES (?1, ?2)", params![taxonomy::genre_key(&n), into])?;
        }
        c.execute("UPDATE genres SET parent_id = ?1 WHERE parent_id = ?2", params![into, f])?;
        c.execute("DELETE FROM genres WHERE id = ?1", [f])?;
        for (et, eid) in affected {
            recompute(c, &et, &eid)?;
        }
    }
    Ok(())
}
