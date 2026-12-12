//! Merging duplicates and splitting/moving sources, plus duplicate detection.

use std::collections::HashMap;

use jammie_api::{DuplicateGroup, DuplicateItem, EntityType};
use jammie_core::{Error, Result, ids, text, time};
use rusqlite::{Connection, OptionalExtension, params};

use crate::library::{edit, genres};

/// Move user-owned attachments (tags, genre rows, links, overrides) from one entity to another.
fn move_attachments(c: &Connection, et: &str, from: &str, into: &str) -> Result<()> {
    for (table, cols) in [
        ("entity_tags", "tag_id, entity_type, entity_id, created_at"),
        ("entity_genres", "entity_type, entity_id, genre_id, source, weight, is_primary"),
        ("external_links", "entity_type, entity_id, provider, external_id, url, confidence, verified, created_at"),
        ("field_overrides", "entity_type, entity_id, field, value, previous, updated_at"),
    ] {
        let select = cols.replace("entity_id", "?1");
        c.execute(
            &format!("INSERT OR IGNORE INTO {table} ({cols}) SELECT {select} FROM {table} WHERE entity_type = ?2 AND entity_id = ?3"),
            params![into, et, from],
        )?;
        c.execute(&format!("DELETE FROM {table} WHERE entity_type = ?1 AND entity_id = ?2"), params![et, from])?;
    }
    c.execute("DELETE FROM effective_genres WHERE entity_type = ?1 AND entity_id = ?2", params![et, from])?;
    c.execute("DELETE FROM match_candidates WHERE entity_type = ?1 AND entity_id = ?2", params![et, from])?;
    c.execute("UPDATE device_pins SET entity_id = ?1 WHERE entity_type = ?2 AND entity_id = ?3
               AND NOT EXISTS (SELECT 1 FROM device_pins p2 WHERE p2.device_id = device_pins.device_id AND p2.entity_type = ?2 AND p2.entity_id = ?1)",
              params![into, et, from])?;
    c.execute("DELETE FROM device_pins WHERE entity_type = ?1 AND entity_id = ?2", params![et, from])?;
    Ok(())
}

/// Keep the better of two nullable rating / loved values.
fn merge_flags(c: &Connection, table: &str, from: &str, into: &str) -> Result<()> {
    c.execute(
        &format!(
            "UPDATE {table} SET
               rating = COALESCE(rating, (SELECT rating FROM {table} WHERE id = ?1)),
               loved_at = COALESCE(loved_at, (SELECT loved_at FROM {table} WHERE id = ?1)),
               updated_at = ?3
             WHERE id = ?2"
        ),
        params![from, into, time::now_ms()],
    )?;
    Ok(())
}

pub fn merge_artists(c: &Connection, into: &str, from: &[String]) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Artist, into)?;
    for f in from.iter().filter(|f| *f != into) {
        crate::library::ensure_exists(c, EntityType::Artist, f)?;
        // Keep the other name as an alias (search finds both spellings/scripts).
        let (name, aliases, mbid): (String, String, Option<String>) =
            c.query_row("SELECT name, aliases, mbid FROM artists WHERE id = ?1", [f], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let into_aliases: String = c.query_row("SELECT aliases FROM artists WHERE id = ?1", [into], |r| r.get(0))?;
        let mut all: Vec<String> = serde_json::from_str(&into_aliases).unwrap_or_default();
        all.push(name);
        all.extend(serde_json::from_str::<Vec<String>>(&aliases).unwrap_or_default());
        all.sort();
        all.dedup();
        c.execute("UPDATE artists SET aliases = ?1 WHERE id = ?2", params![serde_json::to_string(&all)?, into])?;
        for table in ["album_artists", "track_artists"] {
            let key = if table == "album_artists" { "album_id" } else { "track_id" };
            c.execute(
                &format!(
                    "INSERT OR IGNORE INTO {table} ({key}, artist_id, position, join_phrase, role)
                     SELECT {key}, ?1, position, join_phrase, role FROM {table} WHERE artist_id = ?2"
                ),
                params![into, f],
            )?;
            c.execute(&format!("DELETE FROM {table} WHERE artist_id = ?1"), [f])?;
        }
        c.execute("UPDATE OR IGNORE artist_similarity SET artist_id = ?1 WHERE artist_id = ?2", params![into, f])?;
        c.execute("DELETE FROM artist_similarity WHERE artist_id = ?1", [f])?;
        c.execute("UPDATE artist_similarity SET other_artist_id = ?1 WHERE other_artist_id = ?2", params![into, f])?;
        c.execute("DELETE FROM artist_similarity WHERE artist_id = other_artist_id", [])?;
        c.execute("UPDATE OR IGNORE remote_albums SET artist_id = ?1 WHERE artist_id = ?2", params![into, f])?;
        c.execute("DELETE FROM remote_albums WHERE artist_id = ?1", [f])?;
        move_attachments(c, "artist", f, into)?;
        merge_flags(c, "artists", f, into)?;
        c.execute("DELETE FROM artists WHERE id = ?1", [f])?;
        if let Some(m) = mbid {
            c.execute("UPDATE artists SET mbid = ?1 WHERE id = ?2 AND mbid IS NULL", params![m, into])?;
        }
    }
    edit::refresh_credit_strings_for_artist(c, into)?;
    genres::derive_artist(c, into)?;
    c.execute("INSERT OR IGNORE INTO search_dirty VALUES ('artist', ?1)", [into])?;
    Ok(())
}

/// Merge track `from` into `into`: sources, stats, plays, playlist references move.
pub fn merge_tracks(c: &Connection, into: &str, from: &[String]) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Track, into)?;
    for f in from.iter().filter(|f| *f != into) {
        crate::library::ensure_exists(c, EntityType::Track, f)?;
        c.execute("UPDATE sources SET track_id = ?1, preferred = 0 WHERE track_id = ?2", params![into, f])?;
        c.execute("UPDATE plays SET track_id = ?1 WHERE track_id = ?2", params![into, f])?;
        c.execute("UPDATE playlist_items SET track_id = ?1 WHERE track_id = ?2", params![into, f])?;
        let stats: Option<(i64, i64, i64, i64, Option<i64>, Option<i64>)> = c
            .query_row(
                "SELECT play_count, skip_count, imported_plays, ms_played, first_played_at, last_played_at FROM track_stats WHERE track_id = ?1",
                [f],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        if let Some((pc, sc, ip, ms, first, last)) = stats {
            c.execute(
                "INSERT INTO track_stats (track_id, play_count, skip_count, imported_plays, ms_played, first_played_at, last_played_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(track_id) DO UPDATE SET play_count = play_count + ?2, skip_count = skip_count + ?3,
                   imported_plays = imported_plays + ?4, ms_played = ms_played + ?5,
                   first_played_at = MIN(COALESCE(first_played_at, ?6), COALESCE(?6, first_played_at)),
                   last_played_at = MAX(COALESCE(last_played_at, ?7), COALESCE(?7, last_played_at))",
                params![into, pc, sc, ip, ms, first, last],
            )?;
        }
        // Fill gaps in the surviving track's identifiers.
        c.execute(
            "UPDATE tracks SET
               mb_recording_id = COALESCE(mb_recording_id, (SELECT mb_recording_id FROM tracks WHERE id = ?1)),
               isrc = COALESCE(isrc, (SELECT isrc FROM tracks WHERE id = ?1)),
               lyrics = COALESCE(lyrics, (SELECT lyrics FROM tracks WHERE id = ?1)),
               duration_ms = COALESCE(duration_ms, (SELECT duration_ms FROM tracks WHERE id = ?1))
             WHERE id = ?2",
            params![f, into],
        )?;
        move_attachments(c, "track", f, into)?;
        merge_flags(c, "tracks", f, into)?;
        c.execute("DELETE FROM track_stats WHERE track_id = ?1", [f])?;
        let album: String = c.query_row("SELECT album_id FROM tracks WHERE id = ?1", [f], |r| r.get(0))?;
        c.execute("DELETE FROM tracks WHERE id = ?1", [f])?;
        let left: i64 = c.query_row("SELECT COUNT(*) FROM tracks WHERE album_id = ?1", [&album], |r| r.get(0))?;
        if left == 0 {
            edit::delete_album(c, &album)?;
        }
    }
    Ok(())
}

/// Merge album `from` into `into`. Tracks at the same disc/position with similar titles (or the
/// same recording) are merged into one track with several sources; the rest move over.
pub fn merge_albums(c: &Connection, into: &str, from: &[String]) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Album, into)?;
    for f in from.iter().filter(|f| *f != into) {
        crate::library::ensure_exists(c, EntityType::Album, f)?;
        // Album-level data first: merging tracks deletes `f` once its last track is merged away.
        c.execute(
            "INSERT OR IGNORE INTO album_editions SELECT ?1, mb_release_id, title, disambiguation, date, country, format, track_count FROM album_editions WHERE album_id = ?2",
            params![into, f],
        )?;
        c.execute(
            "UPDATE albums SET
               cover_hash = COALESCE(cover_hash, (SELECT cover_hash FROM albums WHERE id = ?1)),
               cover_color = COALESCE(cover_color, (SELECT cover_color FROM albums WHERE id = ?1)),
               mb_release_group_id = COALESCE(mb_release_group_id, (SELECT mb_release_group_id FROM albums WHERE id = ?1)),
               release_date = COALESCE(release_date, (SELECT release_date FROM albums WHERE id = ?1)),
               year = COALESCE(year, (SELECT year FROM albums WHERE id = ?1)),
               added_at = MIN(added_at, COALESCE((SELECT added_at FROM albums WHERE id = ?1), added_at))
             WHERE id = ?2",
            params![f, into],
        )?;
        c.execute("UPDATE remote_albums SET library_album_id = ?1 WHERE library_album_id = ?2", params![into, f])?;
        move_attachments(c, "album", f, into)?;
        merge_flags(c, "albums", f, into)?;
        let load = |album: &str| -> Result<Vec<(String, i32, Option<i32>, String, Option<String>, Option<i64>)>> {
            let mut st = c.prepare("SELECT id, disc_number, track_number, title, mb_recording_id, duration_ms FROM tracks WHERE album_id = ?1")?;
            Ok(st
                .query_map([album], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
                .collect::<Result<_, _>>()?)
        };
        let target = load(into)?;
        let source = load(f)?;
        let mut used = std::collections::HashSet::new();
        for (tid, disc, num, title, rec, dur) in source {
            let hit = target.iter().filter(|t| !used.contains(&t.0)).find(|t| {
                (rec.is_some() && rec == t.4)
                    || ((t.1 == disc && t.2 == num && num.is_some()) || num.is_none() || t.2.is_none())
                        && text::title_similarity(&t.3, &title) >= 0.9
                        && match (dur, t.5) {
                            (Some(a), Some(b)) => (a - b).abs() <= 10_000,
                            _ => true,
                        }
            });
            match hit {
                Some(t) => {
                    used.insert(t.0.clone());
                    merge_tracks(c, &t.0.clone(), &[tid])?;
                }
                None => {
                    c.execute("UPDATE tracks SET album_id = ?1, updated_at = ?2 WHERE id = ?3", params![into, time::now_ms(), tid])?;
                }
            }
        }
        // Merging its last track deletes the album, which is why its own data moved over first.
        c.execute("DELETE FROM albums WHERE id = ?1", [f])?;
    }
    genres::recompute(c, "album", into)?;
    Ok(())
}

/// Move a source to another track.
pub fn move_source(c: &Connection, source_id: &str, track_id: &str) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Track, track_id)?;
    let n = c.execute("UPDATE sources SET track_id = ?1, preferred = 0 WHERE id = ?2", params![track_id, source_id])?;
    if n == 0 {
        return Err(Error::not_found("source"));
    }
    Ok(())
}

/// Split sources off into a new track on the same album (undo a wrong automatic merge).
pub fn split_sources(c: &Connection, track_id: &str, source_ids: &[String]) -> Result<String> {
    let total: i64 = c.query_row("SELECT COUNT(*) FROM sources WHERE track_id = ?1", [track_id], |r| r.get(0))?;
    if source_ids.is_empty() || source_ids.len() as i64 >= total {
        return Err(Error::invalid("choose some, but not all, of the track's sources"));
    }
    let new_id = ids::new_id();
    let now = time::now_ms();
    let n = c.execute(
        "INSERT INTO tracks (id, album_id, disc_number, disc_title, track_number, title, title_fold, sort_key, artist_credit, duration_ms,
                             song_group, is_bonus, edition, metadata_state, provenance, added_at, created_at, updated_at)
         SELECT ?1, album_id, disc_number, disc_title, track_number, title, title_fold, sort_key, artist_credit, duration_ms,
                song_group, is_bonus, edition, 'pending', '{}', added_at, ?2, ?2 FROM tracks WHERE id = ?3",
        params![new_id, now, track_id],
    )?;
    if n == 0 {
        return Err(Error::not_found("track"));
    }
    c.execute(
        "INSERT INTO track_artists (track_id, artist_id, position, join_phrase, role) SELECT ?1, artist_id, position, join_phrase, role FROM track_artists WHERE track_id = ?2",
        params![new_id, track_id],
    )?;
    for s in source_ids {
        let n = c.execute("UPDATE sources SET track_id = ?1, preferred = 0 WHERE id = ?2 AND track_id = ?3", params![new_id, s, track_id])?;
        if n == 0 {
            return Err(Error::not_found("source"));
        }
    }
    Ok(new_id)
}

/// Likely duplicates the automatic matcher wasn't sure enough to merge.
pub fn find_duplicates(c: &Connection, limit: usize) -> Result<Vec<DuplicateGroup>> {
    let mut out = Vec::new();
    // Artists with the same match key.
    let mut st = c.prepare(
        "SELECT name_fold, group_concat(id, ',') FROM artists
         WHERE id IN (SELECT artist_id FROM album_artists UNION SELECT artist_id FROM track_artists)
         GROUP BY name_fold HAVING COUNT(*) > 1 LIMIT ?1",
    )?;
    let groups: Vec<(String, String)> = st.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    for (_, ids_csv) in groups {
        let ids_: Vec<String> = ids_csv.split(',').map(str::to_string).collect();
        let mut items = Vec::new();
        for id in &ids_ {
            let (name, disamb, n): (String, Option<String>, i32) = c.query_row(
                "SELECT name, disambiguation, (SELECT COUNT(*) FROM album_artists WHERE artist_id = ar.id) FROM artists ar WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            items.push(DuplicateItem { id: id.clone(), label: name, sublabel: disamb.or(Some(format!("{n} albums"))), cover: None, source_count: n });
        }
        out.push(DuplicateGroup { kind: EntityType::Artist, reason: "same name".into(), score: 0.8, items });
    }
    // Albums with the same title key and an overlapping main artist.
    let mut st = c.prepare(
        "SELECT a1.id, a2.id FROM albums a1 JOIN albums a2 ON a2.title_fold = a1.title_fold AND a2.id > a1.id
         WHERE EXISTS (SELECT 1 FROM album_artists x JOIN album_artists y ON y.artist_id = x.artist_id
                       WHERE x.album_id = a1.id AND y.album_id = a2.id AND x.role = 'main' AND y.role = 'main')
         LIMIT ?1",
    )?;
    let pairs: Vec<(String, String)> = st.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for (a, b) in pairs {
        let root = groups.iter().find(|(_, v)| v.contains(&a)).map(|(k, _)| k.clone()).unwrap_or(a.clone());
        let e = groups.entry(root.clone()).or_insert_with(|| vec![root]);
        if !e.contains(&b) {
            e.push(b);
        }
    }
    for (_, ids_) in groups {
        let mut items = Vec::new();
        for id in &ids_ {
            let (title, credit, year, cover, n): (String, String, Option<i32>, Option<String>, i32) = c.query_row(
                "SELECT title, artist_credit, year, cover_hash, (SELECT COUNT(*) FROM tracks WHERE album_id = a.id) FROM albums a WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            items.push(DuplicateItem {
                id: id.clone(),
                label: title,
                sublabel: Some(format!("{credit}{} · {n} tracks", year.map(|y| format!(" · {y}")).unwrap_or_default())),
                cover,
                source_count: n,
            });
        }
        out.push(DuplicateGroup { kind: EntityType::Album, reason: "same title and artist".into(), score: 0.7, items });
    }
    // Tracks on the same album with the same song group (e.g. a re-download that didn't merge).
    let mut st = c.prepare(
        "SELECT album_id, song_group, group_concat(id, ',') FROM tracks GROUP BY album_id, song_group HAVING COUNT(*) > 1 LIMIT ?1",
    )?;
    let groups: Vec<(String, String, String)> = st.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    for (_, _, ids_csv) in groups {
        let mut items = Vec::new();
        for id in ids_csv.split(',') {
            let (title, credit, cover, n): (String, String, Option<String>, i32) = c.query_row(
                "SELECT t.title, t.artist_credit, a.cover_hash, (SELECT COUNT(*) FROM sources WHERE track_id = t.id)
                 FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            items.push(DuplicateItem { id: id.to_string(), label: title, sublabel: Some(credit), cover, source_count: n });
        }
        out.push(DuplicateGroup { kind: EntityType::Track, reason: "same song on the same album".into(), score: 0.75, items });
    }
    out.truncate(limit);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_core::ids;

    /// One album holding one track with one file source; returns (album, track).
    fn album(tx: &Connection, title: &str, added_at: i64) -> (String, String) {
        let (a, t) = (ids::new_id(), ids::new_id());
        tx.execute(
            "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, year, added_at, created_at, updated_at)
             VALUES (?1, ?2, ?2, ?2, 'Ninajirachi', NULL, ?3, ?3, ?3)",
            params![a, title, added_at],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, disc_number, track_number, added_at, created_at, updated_at)
             VALUES (?1, ?2, 'Delete (horsegiirL remix)', 'delete horsegiirl remix', 'delete', 'Ninajirachi', ?1, 1, 1, ?3, ?3, ?3)",
            params![t, a, added_at],
        )
        .unwrap();
        tx.execute("INSERT INTO sources (id, track_id, kind, provider, added_at) VALUES (?1, ?2, 'file', 'youtube', ?3)", params![ids::new_id(), t, added_at])
            .unwrap();
        (a, t)
    }

    #[tokio::test]
    async fn merging_a_duplicate_whose_every_track_matches() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let (into, track, from) = s
            .db
            .write(|tx| {
                let (into, track) = album(tx, "Delete (horsegiirL remix)", 2_000);
                let (from, _) = album(tx, "Delete (horsegiirL remix)", 1_000);
                tx.execute("UPDATE albums SET year = 2026, cover_hash = 'abc' WHERE id = ?1", [&from])?;
                Ok((into, track, from))
            })
            .await
            .unwrap();
        let (i2, f2) = (into.clone(), from.clone());
        s.db.write(move |tx| merge_albums(tx, &i2, &[f2])).await.expect("merge succeeds");
        let row = s
            .db
            .read(move |c| {
                Ok((
                    c.query_row("SELECT COUNT(*) FROM albums", [], |r| r.get::<_, i64>(0))?,
                    c.query_row("SELECT added_at, year, cover_hash FROM albums WHERE id = ?1", [&into], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i32>>(1)?, r.get::<_, Option<String>>(2)?))
                    })?,
                    c.query_row("SELECT COUNT(*) FROM sources WHERE track_id = ?1", [&track], |r| r.get::<_, i64>(0))?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(row.0, 1, "the duplicate is gone");
        assert_eq!(row.1, (1_000, Some(2026), Some("abc".into())), "earliest added date and the duplicate's details kept");
        assert_eq!(row.2, 2, "one track with both files");
    }
}
