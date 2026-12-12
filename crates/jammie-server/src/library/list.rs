//! Paginated, sortable, filterable lists of artists / albums / tracks.

use jammie_api::*;
use jammie_core::Result;
use jammie_core::db::util::Params;
use rusqlite::Connection;

use crate::library::summary;
use crate::search::query::{self, GenreIndex, Scope};

#[derive(Debug, Clone)]
pub struct ListParams {
    pub limit: u32,
    pub offset: i64,
    pub sort: Option<String>,
    pub order: Option<SortOrder>,
    pub q: Option<String>,
    pub seed: i64,
    pub letter: Option<String>,
}

impl ListParams {
    pub fn from_query(q: &ListQuery, default_limit: u32) -> ListParams {
        ListParams {
            limit: q.limit.unwrap_or(default_limit).clamp(1, 500),
            offset: q.cursor.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0).max(0),
            sort: q.sort.clone(),
            order: q.order,
            q: q.q.clone().filter(|s| !s.trim().is_empty()),
            seed: q.seed.unwrap_or(7),
            letter: q.letter.clone().filter(|l| !l.is_empty()),
        }
    }
}

fn random_order(alias: &str, seed: i64) -> String {
    format!("(({alias}.rowid * 2654435761 + {}) % 4294967291)", seed.rem_euclid(1_000_000_007))
}

fn letter_clause(col: &str, letter: &str) -> String {
    let l = letter.to_ascii_lowercase();
    if l == "#" {
        format!("NOT (substr({col}, 1, 1) BETWEEN 'a' AND 'z')")
    } else {
        let c = l.chars().next().unwrap_or('a');
        if c.is_ascii_lowercase() { format!("substr({col}, 1, 1) = '{c}'") } else { "1".into() }
    }
}

fn dir(order: Option<SortOrder>, default_desc: bool) -> &'static str {
    match order {
        Some(SortOrder::Asc) => "ASC",
        Some(SortOrder::Desc) => "DESC",
        None if default_desc => "DESC",
        None => "ASC",
    }
}

/// Shared executor: returns (ids, total).
fn run(c: &Connection, from: &str, id_col: &str, wheres: Vec<String>, p: &Params, order_by: &str, lp: &ListParams) -> Result<(Vec<String>, i64)> {
    let where_ = if wheres.is_empty() { "1".into() } else { wheres.join(" AND ") };
    let total: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {from} WHERE {where_}"), &p.as_params()[..], |r| r.get(0))?;
    let sql = format!("SELECT {id_col} FROM {from} WHERE {where_} ORDER BY {order_by} LIMIT {} OFFSET {}", lp.limit, lp.offset);
    let mut st = c.prepare(&sql)?;
    let ids = st.query_map(&p.as_params()[..], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
    Ok((ids, total))
}

fn page<T>(items: Vec<T>, total: i64, lp: &ListParams, fetched: usize) -> Page<T> {
    let next = lp.offset + fetched as i64;
    Page { items, next_cursor: (next < total).then(|| next.to_string()), total: Some(total) }
}

pub fn filter_clauses(c: &Connection, q: Option<&str>, scope: Scope, p: &mut Params) -> Result<(Vec<String>, Option<String>)> {
    let Some(q) = q else { return Ok((vec![], None)) };
    let mut parsed = query::parse(q);
    let genres = GenreIndex::load(c)?;
    let w = query::to_sql(&mut parsed, scope, p, &genres);
    Ok((w, parsed.sort))
}

pub fn albums(c: &Connection, lp: &ListParams) -> Result<Page<AlbumSummary>> {
    let mut p = Params::new();
    let (mut w, qsort) = filter_clauses(c, lp.q.as_deref(), Scope::Album, &mut p)?;
    if let Some(l) = &lp.letter {
        w.push(letter_clause("a.sort_key", l));
    }
    let sort = lp.sort.clone().or(qsort).unwrap_or_else(|| "added".into());
    let plays = "(SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0) FROM tracks t2 JOIN track_stats s ON s.track_id = t2.id WHERE t2.album_id = a.id)";
    let artist_key = "(SELECT ar.sort_key FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id WHERE aa.album_id = a.id AND aa.role = 'main' ORDER BY aa.position LIMIT 1)";
    let order_by = match sort.as_str() {
        "title" => format!("a.sort_key {}", dir(lp.order, false)),
        "artist" => format!("{artist_key} {d}, a.year {d}, a.sort_key", d = dir(lp.order, false)),
        "year" => format!("a.year IS NULL, a.year {}, a.sort_key", dir(lp.order, true)),
        "played" | "plays" => format!("{plays} {}, a.sort_key", dir(lp.order, true)),
        "last_played" => format!(
            "(SELECT MAX(s.last_played_at) FROM tracks t2 JOIN track_stats s ON s.track_id = t2.id WHERE t2.album_id = a.id) {} NULLS LAST",
            dir(lp.order, true)
        ),
        "rating" => format!("a.rating IS NULL, a.rating {}, a.sort_key", dir(lp.order, true)),
        "duration" => format!("(SELECT SUM(t2.duration_ms) FROM tracks t2 WHERE t2.album_id = a.id) {}", dir(lp.order, true)),
        "random" => random_order("a", lp.seed),
        // Share of the tracklist held as files: tracks with a stored file over the album's
        // tracks plus the positions identification found missing (streamed ones don't count).
        "complete" => format!(
            "(SELECT CAST(SUM(EXISTS (SELECT 1 FROM sources s WHERE s.track_id = t2.id AND s.kind = 'file')) AS REAL)
                     / NULLIF(COUNT(*) + json_array_length(a.missing_tracks), 0)
              FROM tracks t2 WHERE t2.album_id = a.id) {d} NULLS LAST, json_array_length(a.missing_tracks), a.sort_key",
            d = dir(lp.order, true)
        ),
        _ => format!("a.added_at {}, a.sort_key", dir(lp.order, true)),
    };
    let (ids, total) = run(c, "albums a", "a.id", w, &p, &order_by, lp)?;
    let n = ids.len();
    Ok(page(summary::album_summaries(c, &ids)?, total, lp, n))
}

pub fn artists(c: &Connection, lp: &ListParams) -> Result<Page<ArtistSummary>> {
    let mut p = Params::new();
    let (mut w, qsort) = filter_clauses(c, lp.q.as_deref(), Scope::Artist, &mut p)?;
    // Only artists that actually have something in the library.
    w.push("(EXISTS (SELECT 1 FROM album_artists aa WHERE aa.artist_id = ar.id) OR EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = ar.id))".into());
    if let Some(l) = &lp.letter {
        w.push(letter_clause("ar.sort_key", l));
    }
    let sort = lp.sort.clone().or(qsort).unwrap_or_else(|| "name".into());
    let plays = "(SELECT COALESCE(SUM(s.play_count + s.imported_plays), 0) FROM track_artists ta2 JOIN track_stats s ON s.track_id = ta2.track_id WHERE ta2.artist_id = ar.id)";
    let order_by = match sort.as_str() {
        "added" => format!("ar.created_at {}", dir(lp.order, true)),
        "played" | "plays" => format!("{plays} {}, ar.sort_key", dir(lp.order, true)),
        "last_played" => format!(
            "(SELECT MAX(s.last_played_at) FROM track_artists ta2 JOIN track_stats s ON s.track_id = ta2.track_id WHERE ta2.artist_id = ar.id) {} NULLS LAST",
            dir(lp.order, true)
        ),
        "album_count" => format!(
            "(SELECT COUNT(*) FROM album_artists aa2 WHERE aa2.artist_id = ar.id AND aa2.role = 'main') {}, ar.sort_key",
            dir(lp.order, true)
        ),
        // Same count as the artist's `track_count`: distinct tracks credited to them.
        "track_count" => format!(
            "(SELECT COUNT(DISTINCT ta2.track_id) FROM track_artists ta2 WHERE ta2.artist_id = ar.id) {}, ar.sort_key",
            dir(lp.order, true)
        ),
        "rating" => format!("ar.rating IS NULL, ar.rating {}, ar.sort_key", dir(lp.order, true)),
        "random" => random_order("ar", lp.seed),
        _ => format!("ar.sort_key {}", dir(lp.order, false)),
    };
    let (ids, total) = run(c, "artists ar", "ar.id", w, &p, &order_by, lp)?;
    let n = ids.len();
    Ok(page(summary::artist_summaries(c, &ids)?, total, lp, n))
}

pub const TRACK_FROM: &str = "tracks t JOIN albums a ON a.id = t.album_id LEFT JOIN track_stats st ON st.track_id = t.id";

pub fn track_order(sort: &str, order: Option<SortOrder>, seed: i64) -> String {
    match sort {
        "title" => format!("t.sort_key {}", dir(order, false)),
        "artist" => format!("t.artist_credit {d}, a.year, a.sort_key, t.disc_number, t.track_number", d = dir(order, false)),
        "album" => format!("a.sort_key {}, t.disc_number, t.track_number", dir(order, false)),
        "year" => format!("a.year IS NULL, a.year {}, a.sort_key, t.disc_number, t.track_number", dir(order, true)),
        "played" | "plays" => format!("(COALESCE(st.play_count, 0) + COALESCE(st.imported_plays, 0)) {}, t.sort_key", dir(order, true)),
        "last_played" => format!("st.last_played_at {} NULLS LAST", dir(order, true)),
        "rating" => format!("t.rating IS NULL, t.rating {}, t.sort_key", dir(order, true)),
        "duration" => format!("t.duration_ms {}", dir(order, true)),
        "random" => random_order("t", seed),
        "position" => "a.sort_key, t.disc_number, t.track_number".into(),
        _ => format!("t.added_at {}, a.sort_key, t.disc_number, t.track_number", dir(order, true)),
    }
}

pub fn tracks(c: &Connection, lp: &ListParams) -> Result<Page<TrackSummary>> {
    let mut p = Params::new();
    let (mut w, qsort) = filter_clauses(c, lp.q.as_deref(), Scope::Track, &mut p)?;
    if let Some(l) = &lp.letter {
        w.push(letter_clause("t.sort_key", l));
    }
    let sort = lp.sort.clone().or(qsort).unwrap_or_else(|| "added".into());
    let order_by = track_order(&sort, lp.order, lp.seed);
    let (ids, total) = run(c, TRACK_FROM, "t.id", w, &p, &order_by, lp)?;
    let n = ids.len();
    Ok(page(summary::track_summaries(c, &ids)?, total, lp, n))
}

/// Track ids matching a query (smart playlists, radio candidate pools).
pub fn track_ids_matching(c: &Connection, q: &str, sort: Option<&str>, limit: Option<u32>) -> Result<Vec<String>> {
    let mut p = Params::new();
    let (w, qsort) = filter_clauses(c, Some(q), Scope::Track, &mut p)?;
    let sort = sort.map(str::to_string).or(qsort).unwrap_or_else(|| "artist".into());
    let where_ = if w.is_empty() { "1".into() } else { w.join(" AND ") };
    let sql = format!(
        "SELECT t.id FROM {TRACK_FROM} WHERE {where_} ORDER BY {} LIMIT {}",
        track_order(&sort, None, crate::util::day_seed()),
        limit.unwrap_or(5000).min(10_000)
    );
    let mut st = c.prepare(&sql)?;
    Ok(st.query_map(&p.as_params()[..], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Artists,
    Albums,
}

/// A–Z offsets for name/title-sorted lists (same filters as the list itself).
pub fn letters_for(c: &Connection, kind: Kind, q: Option<&str>) -> Result<LetterIndex> {
    let mut p = Params::new();
    let (table, alias, scope) = match kind {
        Kind::Artists => ("artists", "ar", Scope::Artist),
        Kind::Albums => ("albums", "a", Scope::Album),
    };
    let (mut w, _) = filter_clauses(c, q.filter(|s| !s.trim().is_empty()), scope, &mut p)?;
    if let Kind::Artists = kind {
        w.push("(EXISTS (SELECT 1 FROM album_artists aa WHERE aa.artist_id = ar.id) OR EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = ar.id))".into());
    }
    let where_ = if w.is_empty() { "1".into() } else { w.join(" AND ") };
    let sql = format!(
        "SELECT CASE WHEN substr({alias}.sort_key, 1, 1) BETWEEN 'a' AND 'z' THEN upper(substr({alias}.sort_key, 1, 1)) ELSE '#' END AS l,
                COUNT(*) FROM {table} {alias} WHERE {where_} GROUP BY l ORDER BY CASE l WHEN '#' THEN 0 ELSE 1 END, l"
    );
    let mut st = c.prepare(&sql)?;
    let mut offset = 0i64;
    let mut letters = Vec::new();
    for row in st.query_map(&p.as_params()[..], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (l, n) = row?;
        letters.push(LetterOffset { letter: l, offset });
        offset += n;
    }
    Ok(LetterIndex { letters })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_core::{ids, time};
    use rusqlite::params;

    /// An album with `files` downloaded tracks, `streamed` tracks without a file, and `missing`
    /// tracklist positions it lacks.
    fn album(tx: &rusqlite::Transaction, title: &str, kind: &str, files: usize, streamed: usize, missing: usize) -> String {
        let (id, now) = (ids::new_id(), time::now_ms());
        let missing_json = serde_json::to_string(
            &(0..missing)
                .map(|i| MissingTrack { disc_number: 1, track_number: 100 + i as i32, title: format!("gone {i}"), duration_ms: None, mb_recording_id: None })
                .collect::<Vec<_>>(),
        )
        .unwrap();
        tx.execute(
            "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, album_type, missing_tracks, added_at, created_at, updated_at)
             VALUES (?1, ?2, ?2, ?2, 'X', ?3, ?4, ?5, ?5, ?5)",
            params![id, title, kind, missing_json, now],
        )
        .unwrap();
        for i in 0..files + streamed {
            let t = ids::new_id();
            tx.execute(
                "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3, ?3, 'X', ?1, ?4, ?4, ?4)",
                params![t, id, format!("{title} {i}"), now],
            )
            .unwrap();
            let kind = if i < files { "file" } else { "remote" };
            tx.execute("INSERT INTO sources (id, track_id, kind, provider, added_at) VALUES (?1, ?2, ?3, 'youtube', ?4)", params![ids::new_id(), t, kind, now])
                .unwrap();
        }
        id
    }

    fn titles(c: &Connection, sort: &str, q: Option<&str>) -> Vec<String> {
        let lp = ListParams { limit: 50, offset: 0, sort: Some(sort.into()), order: None, q: q.map(str::to_string), seed: 1, letter: None };
        albums(c, &lp).unwrap().items.into_iter().map(|a| a.title).collect()
    }

    #[tokio::test]
    async fn singles_filter_and_completeness_sort() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        s.db.write(|tx| {
            album(tx, "half", "album", 2, 0, 2); // 50 %
            album(tx, "full", "album", 3, 0, 0); // 100 %
            album(tx, "streamed", "album", 1, 3, 0); // 25 %: streams don't count
            album(tx, "one of ten", "album", 1, 0, 9); // 10 %, held as one track: not a single
            album(tx, "typed single", "single", 2, 0, 0);
            album(tx, "remix single", "remix", 1, 0, 0);
            album(tx, "lone song", "album", 1, 0, 0);
            Ok(())
        })
        .await
        .unwrap();
        let c = s.db.read(|c| {
            Ok((
                titles(c, "complete", Some("-is:single")),
                titles(c, "title", Some("is:single")),
            ))
        });
        let (albums_by_completeness, singles) = c.await.unwrap();
        assert_eq!(albums_by_completeness, vec!["full", "half", "streamed", "one of ten"]);
        assert_eq!(singles, vec!["lone song", "remix single", "typed single"]);
    }

    #[tokio::test]
    async fn artists_by_track_count() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        s.db.write(|tx| {
            let now = time::now_ms();
            for (name, tracks) in [("Few", 1), ("Many", 3), ("Some", 2)] {
                let (ar, al) = (ids::new_id(), ids::new_id());
                tx.execute(
                    "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, ?2, ?2, ?2, ?2, ?3, ?3)",
                    params![ar, name, now],
                )?;
                tx.execute(
                    "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES (?1, ?2, ?2, ?2, ?2, ?3, ?3, ?3)",
                    params![al, name, now],
                )?;
                for i in 0..tracks {
                    let t = ids::new_id();
                    tx.execute(
                        "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?3, ?3, ?4, ?1, ?5, ?5, ?5)",
                        params![t, al, format!("{name} {i}"), name, now],
                    )?;
                    tx.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![t, ar])?;
                }
            }
            Ok(())
        })
        .await
        .unwrap();
        let names = s
            .db
            .read(|c| {
                let lp = ListParams { limit: 10, offset: 0, sort: Some("track_count".into()), order: None, q: None, seed: 1, letter: None };
                Ok(artists(c, &lp)?.items.into_iter().map(|a| (a.name, a.track_count)).collect::<Vec<_>>())
            })
            .await
            .unwrap();
        assert_eq!(names, vec![("Many".to_string(), 3), ("Some".to_string(), 2), ("Few".to_string(), 1)]);
    }
}
