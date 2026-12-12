//! Search: background FTS indexer + query execution with ranking and fuzzy fallback.

pub mod query;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use jammie_api::*;
use jammie_core::db::util::Params;
use jammie_core::{Result, text};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::library::summary;
use crate::search::query::{GenreIndex, Query, Scope};
use crate::state::AppState;

/// Text as indexed: folded form plus ASCII transliteration when it differs.
pub fn index_text(parts: &[&str]) -> String {
    let mut out = String::new();
    let mut seen = HashSet::new();
    for p in parts {
        if p.trim().is_empty() {
            continue;
        }
        let f = text::fold(p);
        if seen.insert(f.clone()) {
            out.push_str(&f);
            out.push(' ');
        }
        if text::needs_translit(p) {
            let t = text::translit(p);
            if seen.insert(t.clone()) {
                out.push_str(&t);
                out.push(' ');
            }
        }
    }
    out.trim_end().to_string()
}

struct Doc {
    name: String,
    artist: String,
    album: String,
    extra: String,
}

fn names(c: &Connection, sql: &str, id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare_cached(sql)?;
    Ok(st.query_map([id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
}

fn build_doc(c: &Connection, entity_type: &str, id: &str) -> Result<Option<Doc>> {
    let genres = |et: &str, eid: &str| -> Result<Vec<String>> {
        let mut st = c.prepare_cached(
            "SELECT g.name FROM effective_genres eg JOIN genres g ON g.id = eg.genre_id WHERE eg.entity_type = ?1 AND eg.entity_id = ?2",
        )?;
        Ok(st.query_map([et, eid], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
    };
    let tags = |et: &str, eid: &str| -> Result<Vec<String>> {
        let mut st = c.prepare_cached(
            "SELECT t.name FROM entity_tags et JOIN tags t ON t.id = et.tag_id WHERE et.entity_type = ?1 AND et.entity_id = ?2",
        )?;
        Ok(st.query_map([et, eid], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
    };
    Ok(match entity_type {
        "artist" => {
            let row: Option<(String, String, Option<String>)> = c
                .query_row("SELECT name, aliases, disambiguation FROM artists WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            row.map(|(name, aliases, disamb)| -> Result<Doc> {
                let aliases: Vec<String> = serde_json::from_str(&aliases).unwrap_or_default();
                let mut parts: Vec<&str> = vec![&name];
                parts.extend(aliases.iter().map(String::as_str));
                let g = genres("artist", id)?;
                let t = tags("artist", id)?;
                let mut extra: Vec<&str> = g.iter().chain(t.iter()).map(String::as_str).collect();
                if let Some(d) = &disamb {
                    extra.push(d);
                }
                Ok(Doc { name: index_text(&parts), artist: String::new(), album: String::new(), extra: index_text(&extra) })
            })
            .transpose()?
        }
        "album" => {
            let row: Option<(String, String, Option<i32>, Option<String>)> = c
                .query_row("SELECT title, artist_credit, year, label FROM albums WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()?;
            row.map(|(title, credit, year, label)| -> Result<Doc> {
                let artist_names = names(
                    c,
                    "SELECT ar.name || ' ' || ar.aliases FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id WHERE aa.album_id = ?1",
                    id,
                )?;
                let mut ap: Vec<&str> = vec![&credit];
                ap.extend(artist_names.iter().map(String::as_str));
                let g = genres("album", id)?;
                let t = tags("album", id)?;
                let y = year.map(|y| y.to_string()).unwrap_or_default();
                let mut extra: Vec<&str> = g.iter().chain(t.iter()).map(String::as_str).collect();
                extra.push(&y);
                if let Some(l) = &label {
                    extra.push(l);
                }
                Ok(Doc { name: index_text(&[&title]), artist: index_text(&ap), album: String::new(), extra: index_text(&extra) })
            })
            .transpose()?
        }
        "track" => {
            let row: Option<(String, String, String, String)> = c
                .query_row(
                    "SELECT t.title, t.artist_credit, a.title, t.album_id FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            row.map(|(title, credit, album, album_id)| -> Result<Doc> {
                let artist_names = names(
                    c,
                    "SELECT ar.name || ' ' || ar.aliases FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.track_id = ?1",
                    id,
                )?;
                let mut ap: Vec<&str> = vec![&credit];
                ap.extend(artist_names.iter().map(String::as_str));
                let mut g = genres("track", id)?;
                if g.is_empty() {
                    g = genres("album", &album_id)?;
                }
                let t = tags("track", id)?;
                let extra: Vec<&str> = g.iter().chain(t.iter()).map(String::as_str).collect();
                Ok(Doc { name: index_text(&[&title]), artist: index_text(&ap), album: index_text(&[&album]), extra: index_text(&extra) })
            })
            .transpose()?
        }
        "playlist" => c
            .query_row("SELECT name, COALESCE(description, '') FROM playlists WHERE id = ?1", [id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
            .map(|(n, d)| Doc { name: index_text(&[&n]), artist: String::new(), album: String::new(), extra: index_text(&[&d]) }),
        "tag" => c
            .query_row("SELECT name FROM tags WHERE id = ?1", [id], |r| r.get::<_, String>(0))
            .optional()?
            .map(|n| Doc { name: index_text(&[&n]), artist: String::new(), album: String::new(), extra: String::new() }),
        _ => None,
    })
}

fn index_one(tx: &Transaction, entity_type: &str, id: &str) -> Result<()> {
    let rowid: Option<i64> = tx
        .query_row("SELECT rowid FROM search_docs WHERE entity_type = ?1 AND entity_id = ?2", [entity_type, id], |r| r.get(0))
        .optional()?;
    if let Some(r) = rowid {
        tx.execute("DELETE FROM search_fts WHERE rowid = ?1", [r])?;
        tx.execute("DELETE FROM search_words WHERE rowid = ?1", [r])?;
    }
    match build_doc(tx, entity_type, id)? {
        Some(doc) => {
            let r = match rowid {
                Some(r) => r,
                None => {
                    tx.execute("INSERT INTO search_docs (entity_type, entity_id) VALUES (?1, ?2)", [entity_type, id])?;
                    tx.last_insert_rowid()
                }
            };
            for table in ["search_fts", "search_words"] {
                tx.execute(
                    &format!("INSERT INTO {table} (rowid, entity_type, entity_id, name, artist, album, extra) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"),
                    params![r, entity_type, id, doc.name, doc.artist, doc.album, doc.extra],
                )?;
            }
        }
        None => {
            if let Some(r) = rowid {
                tx.execute("DELETE FROM search_docs WHERE rowid = ?1", [r])?;
            }
        }
    }
    Ok(())
}

/// Index up to `batch` dirty entities. Returns how many were processed.
pub async fn index_pending(state: &AppState, batch: usize) -> Result<usize> {
    state
        .db
        .write(move |tx| {
            let items: Vec<(String, String)> = {
                let mut st = tx.prepare("SELECT entity_type, entity_id FROM search_dirty LIMIT ?1")?;
                st.query_map([batch as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
            };
            for (et, id) in &items {
                index_one(tx, et, id)?;
                tx.execute("DELETE FROM search_dirty WHERE entity_type = ?1 AND entity_id = ?2", [et, id])?;
            }
            Ok(items.len())
        })
        .await
}

pub fn spawn_indexer(state: AppState) {
    tokio::spawn(async move {
        loop {
            match index_pending(&state, 400).await {
                Ok(n) if n >= 400 => continue,
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "search indexer failed"),
            }
            tokio::time::sleep(Duration::from_millis(1000)).await;
        }
    });
}

/// Mark everything dirty (full rebuild).
pub async fn reindex_all(state: &AppState) -> Result<()> {
    state
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT OR IGNORE INTO search_dirty SELECT 'artist', id FROM artists;
                 INSERT OR IGNORE INTO search_dirty SELECT 'album', id FROM albums;
                 INSERT OR IGNORE INTO search_dirty SELECT 'track', id FROM tracks;
                 INSERT OR IGNORE INTO search_dirty SELECT 'playlist', id FROM playlists;
                 INSERT OR IGNORE INTO search_dirty SELECT 'tag', id FROM tags;",
            )?;
            Ok(())
        })
        .await
}

/// FTS candidates (entity id → relevance, higher is better) for all positive text terms.
fn fts_candidates(c: &Connection, q: &Query, entity: &str, limit: usize) -> Result<Option<HashMap<String, f64>>> {
    let positive: Vec<&query::Term> = q.terms.iter().filter(|t| !t.negated).collect();
    if positive.is_empty() {
        return Ok(None);
    }
    let mut long = Vec::new();
    let mut short = Vec::new();
    for t in positive {
        let (table, expr) = query::fts_expr(&t.text, None);
        if table == "search_fts" { long.push(expr) } else { short.push(expr) }
    }
    let mut result: Option<HashMap<String, f64>> = None;
    for (table, exprs) in [("search_fts", long), ("search_words", short)] {
        if exprs.is_empty() {
            continue;
        }
        let m = exprs.join(" AND ");
        let sql = format!(
            "SELECT entity_id, bm25({table}, 0.0, 0.0, 10.0, 4.0, 3.0, 1.0) FROM {table}
             WHERE {table} MATCH ?1 AND entity_type = ?2 ORDER BY 2 LIMIT ?3"
        );
        let mut st = c.prepare(&sql)?;
        let rows: HashMap<String, f64> = st
            .query_map(params![m, entity, limit as i64], |r| Ok((r.get::<_, String>(0)?, -r.get::<_, f64>(1)?)))?
            .collect::<Result<_, _>>()?;
        result = Some(match result {
            None => rows,
            Some(prev) => prev.into_iter().filter_map(|(k, v)| rows.get(&k).map(|w| (k, v + w))).collect(),
        });
    }
    Ok(result)
}

/// Apply the non-text part of the query to candidate ids (or list from scratch when no text).
/// Ids matching the filters (and FTS candidates) in `scope`, plus the query warnings for that scope.
fn filter_ids(c: &Connection, q: &Query, scope: Scope, cands: Option<&HashMap<String, f64>>, genres: &GenreIndex, limit: usize) -> Result<(Vec<String>, Vec<String>)> {
    let mut fq = q.clone();
    fq.terms.retain(|t| t.negated);
    let mut p = Params::new();
    let mut w = query::to_sql(&mut fq, scope, &mut p, genres);
    let warnings = fq.warnings.clone();
    let (from, id_col, order) = match scope {
        Scope::Track => (crate::library::list::TRACK_FROM, "t.id", "(COALESCE(st.play_count,0)+COALESCE(st.imported_plays,0)) DESC"),
        Scope::Album => ("albums a", "a.id", "a.added_at DESC"),
        Scope::Artist => ("artists ar", "ar.id", "ar.sort_key"),
    };
    if let Some(cands) = cands {
        if cands.is_empty() {
            return Ok((vec![], warnings));
        }
        let list = p.push_list(cands.keys().cloned());
        w.push(format!("{id_col} IN ({list})"));
    } else if w.is_empty() {
        return Ok((vec![], warnings));
    }
    let sql = format!("SELECT {id_col} FROM {from} WHERE {} ORDER BY {order} LIMIT {limit}", w.join(" AND "));
    let mut st = c.prepare(&sql)?;
    let ids = st.query_map(&p.as_params()[..], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok((ids, warnings))
}

/// Re-rank: bm25 + exact/prefix name match + popularity.
fn rank(ids: Vec<String>, cands: Option<&HashMap<String, f64>>, names: &HashMap<String, (String, i64)>, query_key: &str) -> Vec<(String, f64)> {
    let mut scored: Vec<(String, f64)> = ids
        .into_iter()
        .map(|id| {
            let base = cands.and_then(|c| c.get(&id)).copied().unwrap_or(0.0);
            let (name, plays) = names.get(&id).cloned().unwrap_or_default();
            let k = text::match_key(&name);
            let mut s = base;
            if !query_key.is_empty() {
                if k == query_key {
                    s += 30.0;
                } else if k.starts_with(query_key) {
                    s += 12.0;
                } else if k.contains(query_key) {
                    s += 4.0;
                }
            }
            s += (1.0 + plays as f64).ln();
            (id, s)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

fn names_for(c: &Connection, scope: Scope, ids: &[String]) -> Result<HashMap<String, (String, i64)>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut p = Params::new();
    let list = p.push_list(ids.iter().cloned());
    let sql = match scope {
        Scope::Artist => format!(
            "SELECT ar.id, ar.name, (SELECT COALESCE(SUM(s.play_count + s.imported_plays),0) FROM track_artists ta JOIN track_stats s ON s.track_id = ta.track_id WHERE ta.artist_id = ar.id) FROM artists ar WHERE ar.id IN ({list})"
        ),
        Scope::Album => format!(
            "SELECT a.id, a.title, (SELECT COALESCE(SUM(s.play_count + s.imported_plays),0) FROM tracks t JOIN track_stats s ON s.track_id = t.id WHERE t.album_id = a.id) FROM albums a WHERE a.id IN ({list})"
        ),
        Scope::Track => format!(
            "SELECT t.id, t.title, COALESCE(st.play_count,0) + COALESCE(st.imported_plays,0) FROM tracks t LEFT JOIN track_stats st ON st.track_id = t.id WHERE t.id IN ({list})"
        ),
    };
    let mut st = c.prepare(&sql)?;
    let out = st
        .query_map(&p.as_params()[..], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, String>(1)?, r.get::<_, i64>(2)?))))?
        .collect::<Result<_, _>>()?;
    Ok(out)
}

/// Jaro-Winkler over name keys when FTS finds nothing (typos).
fn fuzzy(c: &Connection, table: &str, col: &str, key: &str, limit: usize) -> Result<Vec<(String, f64)>> {
    let mut st = c.prepare(&format!("SELECT id, {col} FROM {table}"))?;
    let mut out: Vec<(String, f64)> = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(id, k)| {
            let s = strsim_jw(key, &k);
            (s >= 0.86).then_some((id, s))
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(limit);
    Ok(out)
}

fn strsim_jw(a: &str, b: &str) -> f64 {
    text::key_similarity(a, b)
}

pub fn search(c: &Connection, raw: &str, types: Option<&str>, limit: usize) -> Result<SearchResponse> {
    let started = Instant::now();
    let mut q = query::parse(raw);
    let genres = GenreIndex::load(c)?;
    let want = |t: &str| types.map(|ts| ts.split(',').any(|x| x.trim() == t)).unwrap_or(true);
    let query_key = text::match_key(&q.free_text());
    let mut fuzzy_used = false;

    let mut results: HashMap<&str, Vec<(String, f64)>> = HashMap::new();
    // Warnings shown to the user: those raised in every scope searched (a filter that only
    // applies to tracks is not an error when artists are searched too).
    let mut warnings: Option<Vec<String>> = None;
    for (scope, key) in [(Scope::Artist, "artist"), (Scope::Album, "album"), (Scope::Track, "track")] {
        if !want(key) {
            continue;
        }
        let cands = fts_candidates(c, &q, key, 300)?;
        let (ids, w) = filter_ids(c, &q, scope, cands.as_ref(), &genres, 300)?;
        warnings = Some(match warnings {
            None => w,
            Some(prev) => prev.into_iter().filter(|x| w.contains(x)).collect(),
        });
        let names = names_for(c, scope, &ids)?;
        let ranked = rank(ids, cands.as_ref(), &names, &query_key);
        results.insert(key, ranked);
    }
    let found: usize = results.values().map(Vec::len).sum();
    if found == 0 && query_key.chars().count() >= 3 && q.filters.is_empty() {
        fuzzy_used = true;
        if want("artist") {
            results.insert("artist", fuzzy(c, "artists", "name_fold", &query_key, limit)?);
        }
        if want("album") {
            results.insert("album", fuzzy(c, "albums", "title_fold", &query_key, limit)?);
        }
        if want("track") {
            results.insert("track", fuzzy(c, "tracks", "title_fold", &query_key, limit)?);
        }
    }

    // Top hit: best score across types, preferring artists > albums > tracks on ties.
    let mut top: Option<(EntityType, String, f64)> = None;
    for (key, et, bias) in [("artist", EntityType::Artist, 2.0), ("album", EntityType::Album, 1.0), ("track", EntityType::Track, 0.0)] {
        if let Some((id, s)) = results.get(key).and_then(|v| v.first()) {
            let s = s + bias;
            if top.as_ref().map(|t| s > t.2).unwrap_or(true) {
                top = Some((et, id.clone(), s));
            }
        }
    }
    let take = |k: &str| -> Vec<String> { results.get(k).map(|v| v.iter().take(limit).map(|(id, _)| id.clone()).collect()).unwrap_or_default() };

    let playlists = if want("playlist") && q.has_text() {
        let ids: Vec<String> = fts_candidates(c, &q, "playlist", limit)?
            .map(|m| {
                let mut v: Vec<(String, f64)> = m.into_iter().collect();
                v.sort_by(|a, b| b.1.total_cmp(&a.1));
                v.into_iter().map(|(k, _)| k).collect()
            })
            .unwrap_or_default();
        summary::playlist_summaries(c, &ids)?
    } else {
        vec![]
    };

    let (genre_refs, tag_refs) = if q.has_text() {
        let f = text::fold(&q.free_text());
        let like = format!("%{f}%");
        let mut st = c.prepare("SELECT id, name FROM genres WHERE jm_fold(name) LIKE ?1 OR id LIKE ?2 ORDER BY length(name) LIMIT 10")?;
        let g = if want("genre") {
            st.query_map(params![like, format!("%{}%", text::slug(&q.free_text()))], |r| Ok(GenreRef { id: r.get(0)?, name: r.get(1)? }))?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            vec![]
        };
        let mut st = c.prepare("SELECT id, name, color FROM tags WHERE name_fold LIKE ?1 ORDER BY length(name) LIMIT 10")?;
        let t = if want("tag") {
            st.query_map([like], |r| Ok(TagRef { id: r.get(0)?, name: r.get(1)?, color: r.get(2)? }))?.collect::<Result<Vec<_>, _>>()?
        } else {
            vec![]
        };
        (g, t)
    } else {
        (vec![], vec![])
    };

    for w in warnings.unwrap_or_default() {
        if !q.warnings.contains(&w) {
            q.warnings.push(w);
        }
    }
    Ok(SearchResponse {
        top: top.map(|(kind, id, _)| TopHit { kind, id }),
        artists: summary::artist_summaries(c, &take("artist"))?,
        albums: summary::album_summaries(c, &take("album"))?,
        tracks: summary::track_summaries(c, &take("track"))?,
        playlists,
        genres: genre_refs,
        tags: tag_refs,
        fuzzy: fuzzy_used,
        took_ms: started.elapsed().as_millis() as i32,
        query: q.to_api(),
    })
}

/// Fast type-ahead suggestions.
pub fn suggest(c: &Connection, raw: &str, limit: usize) -> Result<Vec<Suggestion>> {
    let res = search(c, raw, Some("artist,album,track,genre,tag,playlist"), 4)?;
    let mut groups: Vec<Vec<Suggestion>> = vec![
        res.artists.into_iter().map(|a| Suggestion { kind: EntityType::Artist, id: a.id, label: a.name, sublabel: Some("Artist".into()), image: a.image }).collect(),
        res.albums.into_iter().map(|a| Suggestion { kind: EntityType::Album, id: a.id, label: a.title, sublabel: Some(a.artist_credit), image: a.cover }).collect(),
        res.tracks.into_iter().map(|t| Suggestion { kind: EntityType::Track, id: t.id, label: t.title, sublabel: Some(t.artist_credit), image: t.cover }).collect(),
        res.genres.into_iter().take(2).map(|g| Suggestion { kind: EntityType::Genre, id: g.id, label: g.name, sublabel: Some("Genre".into()), image: None }).collect(),
        res.tags.into_iter().take(2).map(|t| Suggestion { kind: EntityType::Tag, id: t.id, label: t.name, sublabel: Some("Tag".into()), image: None }).collect(),
        res.playlists
            .into_iter()
            .take(2)
            .map(|p| Suggestion { kind: EntityType::Playlist, id: p.id, label: p.name, sublabel: Some("Playlist".into()), image: p.covers.first().cloned() })
            .collect(),
    ];
    // Share the slots round-robin so a word that also matches many tagged artists, albums and
    // songs ("hyperpop") still offers the genre itself; then list kinds in their usual order.
    let mut keep = vec![0usize; groups.len()];
    let mut left = limit;
    while left > 0 {
        let mut took = false;
        for (g, n) in groups.iter().zip(keep.iter_mut()) {
            if left > 0 && *n < g.len() {
                *n += 1;
                left -= 1;
                took = true;
            }
        }
        if !took {
            break;
        }
    }
    for (g, n) in groups.iter_mut().zip(&keep) {
        g.truncate(*n);
    }
    let mut out: Vec<Suggestion> = groups.into_iter().flatten().collect();
    // Put the top hit first.
    if let Some(top) = res.top
        && let Some(pos) = out.iter().position(|s| s.id == top.id)
    {
        let s = out.remove(pos);
        out.insert(0, s);
    }
    Ok(out)
}
