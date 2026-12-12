//! Playlists: manual (fractional-index ordered), smart (query language, materialised so
//! clients can sync and pin them) and radio (snapshot of a generated radio, regenerable).

use std::collections::{HashMap, HashSet};

use jammie_api::*;
use jammie_core::{Error, Result, ids, time};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::library::summary;

// ---------------------------------------------------------------------------------------------
// Fractional index (same algorithm as web/src/lib/fractional.ts)
// ---------------------------------------------------------------------------------------------

pub mod position {
    use jammie_core::{Error, Result};

    pub const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    const BASE: usize = 62;

    fn digit(c: Option<u8>) -> usize {
        match c {
            None => 0,
            Some(c) => DIGITS.iter().position(|d| *d == c).unwrap_or(0),
        }
    }

    fn midpoint(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
        if let Some(b) = b {
            let mut n = 0;
            while n < b.len() && a.get(n).copied().unwrap_or(b'0') == b[n] {
                n += 1;
            }
            if n > 0 {
                let mut out = b[..n].to_vec();
                out.extend(midpoint(a.get(n..).unwrap_or(&[]), Some(&b[n..])));
                return out;
            }
        }
        let da = digit(a.first().copied());
        let db = match b {
            Some(b) => digit(b.first().copied()),
            None => BASE,
        };
        if db - da > 1 {
            return vec![DIGITS[(da + db).div_ceil(2)]];
        }
        if let Some(b) = b
            && b.len() > 1
        {
            return b[..1].to_vec();
        }
        let mut out = vec![DIGITS[da]];
        out.extend(midpoint(a.get(1..).unwrap_or(&[]), None));
        out
    }

    pub fn is_valid(k: &str) -> bool {
        !k.is_empty() && !k.ends_with('0') && k.bytes().all(|c| DIGITS.contains(&c))
    }

    /// Key strictly between `a` and `b` (either open).
    pub fn between(a: Option<&str>, b: Option<&str>) -> Result<String> {
        if let (Some(a), Some(b)) = (a, b)
            && a >= b
        {
            return Err(Error::other(format!("fractional index: {a} >= {b}")));
        }
        for k in [a, b].into_iter().flatten() {
            if !is_valid(k) {
                return Err(Error::other(format!("invalid fractional index {k:?}")));
            }
        }
        let v = midpoint(a.unwrap_or("").as_bytes(), b.map(str::as_bytes));
        Ok(String::from_utf8(v).expect("ascii digits"))
    }

    /// `n` ascending keys between `a` and `b`, balanced.
    pub fn n_between(a: Option<&str>, b: Option<&str>, n: usize) -> Result<Vec<String>> {
        if n == 0 {
            return Ok(vec![]);
        }
        if n == 1 {
            return Ok(vec![between(a, b)?]);
        }
        let mid = n / 2;
        let m = between(a, b)?;
        let mut out = n_between(a, Some(&m), mid)?;
        out.push(m.clone());
        out.extend(n_between(Some(&m), b, n - mid - 1)?);
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn matches_web_algorithm_basics() {
            let a = between(None, None).unwrap();
            assert_eq!(a, "V"); // round((0 + 62) / 2) = 31 → 'V'
            let b = between(Some(&a), None).unwrap();
            let c = between(None, Some(&a)).unwrap();
            assert!(c < a && a < b);
            let m = between(Some(&a), Some(&b)).unwrap();
            assert!(a < m && m < b);
        }

        #[test]
        fn repeated_inserts_stay_valid() {
            let mut lo = between(None, None).unwrap();
            let hi = between(Some(&lo), None).unwrap();
            for _ in 0..300 {
                let k = between(Some(&lo), Some(&hi)).unwrap();
                assert!(is_valid(&k) && lo < k && k < hi, "{lo} {k} {hi}");
                lo = k;
            }
            let mut hi = between(None, None).unwrap();
            for _ in 0..300 {
                let k = between(None, Some(&hi)).unwrap();
                assert!(is_valid(&k) && k < hi);
                hi = k;
            }
        }

        #[test]
        fn n_keys_sorted_unique() {
            let keys = n_between(Some("a"), Some("b"), 25).unwrap();
            assert_eq!(keys.len(), 25);
            let mut sorted = keys.clone();
            sorted.sort();
            assert_eq!(sorted, keys);
            assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), 25);
            assert!(keys.iter().all(|k| k.as_str() > "a" && k.as_str() < "b" && is_valid(k)));
            let many = n_between(None, None, 5000).unwrap();
            assert!(many.windows(2).all(|w| w[0] < w[1]));
            assert!(many.iter().all(|k| k.len() <= 4));
        }

        #[test]
        fn rejects_inverted() {
            assert!(between(Some("b"), Some("a")).is_err());
        }
    }
}

// ---------------------------------------------------------------------------------------------

fn kind_str(k: PlaylistKind) -> &'static str {
    match k {
        PlaylistKind::Manual => "manual",
        PlaylistKind::Smart => "smart",
        PlaylistKind::Radio => "radio",
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    pub id: String,
    pub kind: String,
    pub smart_query: Option<String>,
    pub smart_sort: Option<String>,
    pub smart_limit: Option<i64>,
    pub radio_spec: Option<String>,
}

pub fn row(c: &Connection, id: &str) -> Result<Row> {
    c.query_row("SELECT id, kind, smart_query, smart_sort, smart_limit, radio_spec FROM playlists WHERE id = ?1", [id], |r| {
        Ok(Row { id: r.get(0)?, kind: r.get(1)?, smart_query: r.get(2)?, smart_sort: r.get(3)?, smart_limit: r.get(4)?, radio_spec: r.get(5)? })
    })
    .optional()?
    .ok_or_else(|| Error::not_found("playlist"))
}

pub fn list(c: &Connection) -> Result<Vec<PlaylistSummary>> {
    let mut st = c.prepare("SELECT id FROM playlists ORDER BY pinned DESC, updated_at DESC")?;
    let ids: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    summary::playlist_summaries(c, &ids)
}

pub fn detail(c: &Connection, id: &str) -> Result<PlaylistDetail> {
    let r = row(c, id)?;
    let playlist = summary::playlist_summaries(c, &[id.to_string()])?.pop().ok_or_else(|| Error::not_found("playlist"))?;
    let mut st = c.prepare("SELECT id, position, added_at, track_id, remote FROM playlist_items WHERE playlist_id = ?1 ORDER BY position, id")?;
    let raw: Vec<(String, String, i64, Option<String>, Option<String>)> =
        st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
    let track_ids: Vec<String> = raw.iter().filter_map(|r| r.3.clone()).collect();
    let mut tracks: HashMap<String, TrackSummary> = summary::track_summaries(c, &track_ids)?.into_iter().map(|t| (t.id.clone(), t)).collect();
    let items = raw
        .into_iter()
        .map(|(iid, pos, added_at, tid, remote)| {
            let track = tid.as_ref().and_then(|t| tracks.get(t).cloned());
            let remote: Option<RemoteTrack> = remote.and_then(|j| serde_json::from_str(&j).ok());
            PlaylistItem { id: iid, position: pos, added_at, track, remote }
        })
        .collect();
    tracks.clear();
    Ok(PlaylistDetail {
        playlist,
        items,
        smart_query: r.smart_query,
        smart_sort: r.smart_sort,
        smart_limit: r.smart_limit.map(|v| v as i32),
        radio: r.radio_spec.and_then(|j| serde_json::from_str(&j).ok()),
    })
}

fn touch(tx: &Transaction, id: &str) -> Result<()> {
    tx.execute("UPDATE playlists SET updated_at = ?2 WHERE id = ?1", params![id, time::now_ms()])?;
    Ok(())
}

fn validate_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 200 {
        return Err(Error::invalid("playlist name must be 1..200 characters"));
    }
    Ok(n.to_string())
}

fn validate_smart(query: Option<&str>, limit: Option<i32>) -> Result<()> {
    let q = query.map(str::trim).unwrap_or("");
    if q.is_empty() {
        return Err(Error::invalid("smart playlists need a query"));
    }
    if q.len() > 2000 {
        return Err(Error::invalid("query too long"));
    }
    if let Some(l) = limit
        && !(1..=10_000).contains(&l)
    {
        return Err(Error::invalid("smart_limit must be 1..10000"));
    }
    Ok(())
}

/// Point remote playlist items at the library track they now correspond to (downloaded since, or
/// added another way), matched like an import does: provider id, then artist + title. Returns the
/// number of items linked; their playlists are touched so clients refresh them.
pub fn link_remote_items(tx: &Transaction) -> Result<usize> {
    let rows: Vec<(String, String, String)> = {
        let mut st = tx.prepare("SELECT id, playlist_id, remote FROM playlist_items WHERE track_id IS NULL AND remote IS NOT NULL")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    let mut touched = HashSet::new();
    let mut linked = 0;
    for (item, playlist, json) in rows {
        let Ok(remote) = serde_json::from_str::<RemoteTrack>(&json) else { continue };
        let mut one = [remote];
        crate::api::remote::annotate_tracks(tx, &mut one)?;
        let [remote] = one;
        if let Some(track) = remote.library_track_id {
            linked += tx.execute("UPDATE playlist_items SET track_id = ?2, remote = NULL WHERE id = ?1 AND track_id IS NULL", params![item, track])?;
            touched.insert(playlist);
        }
    }
    for p in touched {
        touch(tx, &p)?;
    }
    Ok(linked)
}

/// One item to insert: a library track or a remote track.
#[derive(Debug, Clone)]
pub enum NewItem {
    Track(String),
    Remote(RemoteTrack),
}

/// Insert items at a position. `item_ids` (client generated, for offline replays) must match
/// the item count; existing ids are skipped so replays are idempotent. Unknown tracks are
/// skipped. Returns the number inserted.
pub fn insert_items(tx: &Transaction, playlist_id: &str, items: Vec<NewItem>, at: Option<&InsertPosition>, item_ids: Option<&[String]>) -> Result<usize> {
    if let Some(ids) = item_ids {
        if ids.len() != items.len() {
            return Err(Error::invalid("item_ids must match the number of items"));
        }
        if ids.iter().any(|i| i.is_empty() || i.len() > 64) {
            return Err(Error::invalid("invalid item id"));
        }
    }
    let mut pairs: Vec<(String, NewItem)> = Vec::new();
    for (i, it) in items.into_iter().enumerate() {
        let iid = item_ids.map(|v| v[i].clone()).unwrap_or_else(ids::new_id);
        let exists: Option<String> = tx.query_row("SELECT playlist_id FROM playlist_items WHERE id = ?1", [&iid], |r| r.get(0)).optional()?;
        match exists {
            Some(p) if p == playlist_id => continue, // replayed
            Some(_) => return Err(Error::Conflict("item id already used in another playlist".into())),
            None => {}
        }
        if let NewItem::Track(t) = &it {
            let ok: Option<i64> = tx.query_row("SELECT 1 FROM tracks WHERE id = ?1", [t], |r| r.get(0)).optional()?;
            if ok.is_none() {
                continue;
            }
        }
        pairs.push((iid, it));
    }
    if pairs.is_empty() {
        return Ok(0);
    }
    let (lo, hi) = bounds(tx, playlist_id, at, &HashSet::new())?;
    let keys = position::n_between(lo.as_deref(), hi.as_deref(), pairs.len())?;
    let now = time::now_ms();
    let mut st = tx.prepare_cached("INSERT INTO playlist_items (id, playlist_id, position, track_id, remote, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for ((iid, it), key) in pairs.iter().zip(keys) {
        let (track, remote) = match it {
            NewItem::Track(t) => (Some(t.clone()), None),
            NewItem::Remote(r) => (None, Some(serde_json::to_string(r)?)),
        };
        st.execute(params![iid, playlist_id, key, track, remote, now])?;
    }
    touch(tx, playlist_id)?;
    Ok(pairs.len())
}

/// Neighbouring positions for an insert, ignoring `skip` (items being moved).
fn bounds(c: &Connection, playlist_id: &str, at: Option<&InsertPosition>, skip: &HashSet<String>) -> Result<(Option<String>, Option<String>)> {
    let mut st = c.prepare_cached("SELECT id, position FROM playlist_items WHERE playlist_id = ?1 ORDER BY position, id")?;
    let all: Vec<(String, String)> = st
        .query_map([playlist_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|(id, _)| !skip.contains(id))
        .collect();
    let mode = at.map(|a| a.mode).unwrap_or(InsertMode::End);
    Ok(match mode {
        InsertMode::Start => (None, all.first().map(|x| x.1.clone())),
        InsertMode::End => (all.last().map(|x| x.1.clone()), None),
        InsertMode::Before | InsertMode::After => {
            let anchor = at.and_then(|a| a.item_id.as_deref()).ok_or_else(|| Error::invalid("before/after needs item_id"))?;
            let idx = all.iter().position(|x| x.0 == anchor).ok_or_else(|| Error::invalid("anchor item not in playlist"))?;
            if mode == InsertMode::Before {
                (if idx > 0 { Some(all[idx - 1].1.clone()) } else { None }, Some(all[idx].1.clone()))
            } else {
                (Some(all[idx].1.clone()), all.get(idx + 1).map(|x| x.1.clone()))
            }
        }
    })
}

/// Rewrite positions when two neighbours collide (possible after concurrent offline edits
/// assigned identical keys).
fn normalize_if_needed(tx: &Transaction, playlist_id: &str) -> Result<()> {
    let dupes: i64 = tx.query_row(
        "SELECT COUNT(*) FROM (SELECT position FROM playlist_items WHERE playlist_id = ?1 GROUP BY position HAVING COUNT(*) > 1)",
        [playlist_id],
        |r| r.get(0),
    )?;
    let longest: i64 = tx.query_row("SELECT COALESCE(MAX(length(position)), 0) FROM playlist_items WHERE playlist_id = ?1", [playlist_id], |r| r.get(0))?;
    if dupes == 0 && longest < 24 {
        return Ok(());
    }
    let mut st = tx.prepare("SELECT id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position, id")?;
    let ids: Vec<String> = st.query_map([playlist_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let keys = position::n_between(None, None, ids.len())?;
    for (id, k) in ids.iter().zip(keys) {
        tx.execute("UPDATE playlist_items SET position = ?2 WHERE id = ?1", params![id, k])?;
    }
    Ok(())
}

fn ensure_editable(r: &Row) -> Result<()> {
    if r.kind == "smart" {
        return Err(Error::invalid("smart playlists are defined by their query; edit the query instead"));
    }
    Ok(())
}

pub fn create(tx: &Transaction, req: &CreatePlaylist, radio_items: Option<Vec<NewItem>>) -> Result<String> {
    let name = validate_name(&req.name)?;
    let kind = req.kind.unwrap_or(if req.smart_query.is_some() { PlaylistKind::Smart } else { PlaylistKind::Manual });
    if kind == PlaylistKind::Smart {
        validate_smart(req.smart_query.as_deref(), req.smart_limit)?;
    }
    if kind == PlaylistKind::Radio && req.radio.is_none() {
        return Err(Error::invalid("radio playlists need a radio request"));
    }
    let id = match &req.id {
        Some(id) if !id.is_empty() && id.len() <= 64 => {
            if tx.query_row("SELECT 1 FROM playlists WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some() {
                return Ok(id.clone()); // offline replay
            }
            id.clone()
        }
        Some(_) => return Err(Error::invalid("invalid playlist id")),
        None => ids::new_id(),
    };
    let now = time::now_ms();
    let radio_spec = req.radio.as_ref().map(serde_json::to_string).transpose()?;
    tx.execute(
        "INSERT INTO playlists (id, name, description, kind, smart_query, smart_sort, smart_limit, radio_spec, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            id,
            name,
            req.description.as_deref().map(str::trim).filter(|d| !d.is_empty()),
            kind_str(kind),
            req.smart_query.as_deref().map(str::trim),
            req.smart_sort,
            req.smart_limit,
            radio_spec,
            now
        ],
    )?;
    match kind {
        PlaylistKind::Smart => {
            refresh_smart(tx, &id)?;
        }
        PlaylistKind::Radio => {
            insert_items(tx, &id, radio_items.unwrap_or_default(), None, None)?;
        }
        PlaylistKind::Manual => {
            let items: Vec<NewItem> = req.track_ids.iter().cloned().map(NewItem::Track).collect();
            insert_items(tx, &id, items, None, None)?;
        }
    }
    Ok(id)
}

pub fn update(tx: &Transaction, id: &str, req: &UpdatePlaylist) -> Result<()> {
    let r = row(tx, id)?;
    if let Some(n) = &req.name {
        tx.execute("UPDATE playlists SET name = ?2 WHERE id = ?1", params![id, validate_name(n)?])?;
    }
    if let Some(d) = &req.description {
        let d = d.trim();
        tx.execute("UPDATE playlists SET description = ?2 WHERE id = ?1", params![id, if d.is_empty() { None } else { Some(d) }])?;
    }
    if let Some(p) = req.pinned {
        tx.execute("UPDATE playlists SET pinned = ?2 WHERE id = ?1", params![id, p as i64])?;
    }
    let smart_changed = req.smart_query.is_some() || req.smart_sort.is_some() || req.smart_limit.is_some();
    if smart_changed {
        if r.kind != "smart" {
            // Converting a manual playlist into a smart one drops its items.
            if req.smart_query.is_none() {
                return Err(Error::invalid("smart_query is required to make a smart playlist"));
            }
        }
        let q = req.smart_query.clone().or(r.smart_query.clone());
        let limit = match req.smart_limit {
            Some(0) => None,
            Some(l) => Some(l),
            None => r.smart_limit.map(|v| v as i32),
        };
        validate_smart(q.as_deref(), limit)?;
        let sort = match &req.smart_sort {
            Some(s) if s.trim().is_empty() => None,
            Some(s) => Some(s.trim().to_string()),
            None => r.smart_sort.clone(),
        };
        tx.execute(
            "UPDATE playlists SET kind = 'smart', smart_query = ?2, smart_sort = ?3, smart_limit = ?4, radio_spec = NULL WHERE id = ?1",
            params![id, q.map(|q| q.trim().to_string()), sort, limit],
        )?;
        refresh_smart(tx, id)?;
    }
    touch(tx, id)
}

pub fn delete(tx: &Transaction, id: &str) -> Result<()> {
    let n = tx.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(Error::not_found("playlist"));
    }
    tx.execute("DELETE FROM device_pins WHERE entity_type = 'playlist' AND entity_id = ?1", [id])?;
    Ok(())
}

pub fn add(tx: &Transaction, id: &str, items: Vec<NewItem>, at: Option<&InsertPosition>, item_ids: Option<&[String]>) -> Result<usize> {
    let r = row(tx, id)?;
    ensure_editable(&r)?;
    if items.len() > 10_000 {
        return Err(Error::invalid("too many items at once"));
    }
    let n = insert_items(tx, id, items, at, item_ids)?;
    normalize_if_needed(tx, id)?;
    Ok(n)
}

pub fn move_items(tx: &Transaction, id: &str, req: &MovePlaylistItems) -> Result<()> {
    let r = row(tx, id)?;
    ensure_editable(&r)?;
    let moving: Vec<String> = {
        let mut seen = HashSet::new();
        req.item_ids.iter().filter(|i| seen.insert((*i).clone())).cloned().collect()
    };
    let skip: HashSet<String> = moving.iter().cloned().collect();
    if let Some(anchor) = &req.at.item_id
        && skip.contains(anchor)
    {
        return Err(Error::invalid("cannot move items relative to themselves"));
    }
    // Only items that are (still) in this playlist.
    let mut present = Vec::new();
    for iid in &moving {
        let ok: Option<i64> = tx.query_row("SELECT 1 FROM playlist_items WHERE id = ?1 AND playlist_id = ?2", params![iid, id], |r| r.get(0)).optional()?;
        if ok.is_some() {
            present.push(iid.clone());
        }
    }
    if present.is_empty() {
        return Ok(());
    }
    let (lo, hi) = bounds(tx, id, Some(&req.at), &skip)?;
    let keys = position::n_between(lo.as_deref(), hi.as_deref(), present.len())?;
    for (iid, k) in present.iter().zip(keys) {
        tx.execute("UPDATE playlist_items SET position = ?2 WHERE id = ?1", params![iid, k])?;
    }
    normalize_if_needed(tx, id)?;
    touch(tx, id)
}

pub fn remove_items(tx: &Transaction, id: &str, item_ids: &[String]) -> Result<usize> {
    let r = row(tx, id)?;
    ensure_editable(&r)?;
    let mut n = 0;
    for iid in item_ids {
        n += tx.execute("DELETE FROM playlist_items WHERE id = ?1 AND playlist_id = ?2", params![iid, id])?;
    }
    if n > 0 {
        touch(tx, id)?;
    }
    Ok(n)
}

/// Replace all items (radio regeneration).
pub fn replace_items(tx: &Transaction, id: &str, items: Vec<NewItem>) -> Result<()> {
    tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
    insert_items(tx, id, items, None, None)?;
    touch(tx, id)
}

/// Re-evaluate a smart playlist and store the result as items (keeping item ids of tracks
/// that stay). Returns true when the content changed.
pub fn refresh_smart(tx: &Transaction, id: &str) -> Result<bool> {
    let r = row(tx, id)?;
    if r.kind != "smart" {
        return Ok(false);
    }
    let q = r.smart_query.unwrap_or_default();
    let limit = r.smart_limit.map(|l| l.clamp(1, 10_000) as u32).or(Some(5000));
    let want = crate::library::list::track_ids_matching(tx, &q, r.smart_sort.as_deref(), limit)?;
    let mut st = tx.prepare("SELECT id, track_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position, id")?;
    let have: Vec<(String, Option<String>)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    drop(st);
    let have_tracks: Vec<&str> = have.iter().filter_map(|h| h.1.as_deref()).collect();
    if have_tracks.len() == have.len() && have_tracks.iter().copied().eq(want.iter().map(String::as_str)) {
        return Ok(false);
    }
    let mut reuse: HashMap<String, String> = have.iter().filter_map(|(iid, t)| t.clone().map(|t| (t, iid.clone()))).collect();
    let keep: HashSet<String> = want.iter().filter_map(|t| reuse.get(t).cloned()).collect();
    for (iid, _) in &have {
        if !keep.contains(iid) {
            tx.execute("DELETE FROM playlist_items WHERE id = ?1", [iid])?;
        }
    }
    let keys = position::n_between(None, None, want.len())?;
    let now = time::now_ms();
    for (t, k) in want.iter().zip(keys) {
        match reuse.remove(t) {
            Some(iid) => {
                tx.execute("UPDATE playlist_items SET position = ?2 WHERE id = ?1 AND position != ?2", params![iid, k])?;
            }
            None => {
                tx.execute(
                    "INSERT INTO playlist_items (id, playlist_id, position, track_id, added_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![ids::new_id(), id, k, t, now],
                )?;
            }
        }
    }
    touch(tx, id)?;
    Ok(true)
}

/// Refresh every smart playlist (scheduled after library changes).
pub fn refresh_all_smart(tx: &Transaction) -> Result<usize> {
    let mut st = tx.prepare("SELECT id FROM playlists WHERE kind = 'smart'")?;
    let ids: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    drop(st);
    let mut n = 0;
    for id in ids {
        match refresh_smart(tx, &id) {
            Ok(true) => n += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(playlist = %id, error = %e, "smart playlist refresh failed"),
        }
    }
    Ok(n)
}

/// Turn radio output into playlist items.
pub fn radio_items(tracks: &[RadioTrack]) -> Vec<NewItem> {
    tracks
        .iter()
        .filter_map(|t| match (&t.track, &t.remote) {
            (Some(tr), _) => Some(NewItem::Track(tr.id.clone())),
            (None, Some(r)) => Some(NewItem::Remote(r.clone())),
            _ => None,
        })
        .collect()
}

/// Remote items: when the library already has the track, store a library reference instead.
pub fn remote_to_items(c: &Connection, mut remote: Vec<RemoteTrack>) -> Result<Vec<NewItem>> {
    crate::api::remote::annotate_tracks(c, &mut remote)?;
    Ok(remote
        .into_iter()
        .map(|r| match r.library_track_id.clone() {
            Some(t) => NewItem::Track(t),
            None => NewItem::Remote(r),
        })
        .collect())
}

// ---------------------------------------------------------------------------------------------
// Import from a provider URL (job)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPayload {
    pub url: String,
    pub name: Option<String>,
    pub download_missing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub playlist_id: String,
    pub total: usize,
    pub in_library: usize,
    pub streamable: usize,
    pub unmatched: usize,
    pub downloads_queued: usize,
}

pub fn job_specs() -> Vec<crate::jobs::JobSpec> {
    vec![crate::job_spec!("playlist.import", crate::jobs::Class::Download, 2, job_import)]
}

async fn job_import(ctx: crate::jobs::JobCtx) -> Result<Option<serde_json::Value>> {
    use jammie_sources::UrlKind;
    use jammie_sources::matcher::{CONFIDENT, TrackQuery, resolve_track};

    let p: ImportPayload = ctx.payload()?;
    let s = ctx.state.clone();
    let integ = s.integrations.get(&s.settings);
    let sources = integ.sources.clone();
    let parsed = sources.parse_url(&p.url).ok_or_else(|| Error::invalid("not a recognised playlist URL"))?;
    let remote = match parsed.kind {
        UrlKind::Playlist => sources.playlist(parsed.provider, &parsed.id).await?,
        UrlKind::Album => {
            let a = sources.album(parsed.provider, &parsed.id).await?;
            jammie_sources::RemotePlaylist {
                provider: a.provider,
                id: a.id,
                url: a.url,
                title: format!("{} – {}", a.artist, a.title),
                description: None,
                artwork_url: a.artwork_url,
                owner: Some(a.artist),
                tracks: a.tracks,
            }
        }
        _ => return Err(Error::invalid("the URL is not a playlist or album")),
    };
    ctx.set_title(format!("Import playlist “{}”", remote.title)).await;
    let total = remote.tracks.len();
    let mut tracks = remote.tracks.clone();
    let st2 = s.clone();
    let annotated = st2
        .db
        .read(move |c| {
            crate::api::remote::annotate_tracks(c, &mut tracks)?;
            Ok(tracks)
        })
        .await?;

    // Non-streamable (Spotify) tracks that aren't in the library: find a streamable match.
    let mut items: Vec<NewItem> = Vec::with_capacity(total);
    let mut missing: Vec<RemoteTrack> = Vec::new();
    let (mut in_library, mut streamable, mut unmatched) = (0, 0, 0);
    for (i, t) in annotated.into_iter().enumerate() {
        ctx.check()?;
        if i % 5 == 0 {
            ctx.progress(i as f32 / total.max(1) as f32, format!("{i}/{total} tracks")).await;
        }
        if let Some(lib) = &t.library_track_id {
            in_library += 1;
            items.push(NewItem::Track(lib.clone()));
            continue;
        }
        let playable = if t.streamable {
            Some(t.clone())
        } else {
            let q = TrackQuery {
                title: t.title.clone(),
                artist: t.artist.clone(),
                album: t.album.clone(),
                duration_ms: t.duration_ms,
                isrc: t.isrc.clone(),
            };
            match resolve_track(&sources, &q, &[], 1).await {
                Ok(v) => v.into_iter().find(|r| r.score >= CONFIDENT).map(|r| r.track),
                Err(_) => None,
            }
        };
        match playable {
            Some(pt) => {
                streamable += 1;
                missing.push(pt.clone());
                items.push(NewItem::Remote(pt));
            }
            None => {
                unmatched += 1;
                items.push(NewItem::Remote(t)); // kept for reference; the client shows it as unavailable
            }
        }
    }
    let name = p.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or(remote.title.clone());
    let description = remote.description.clone().or_else(|| Some(format!("Imported from {}", remote.url)));
    let req = CreatePlaylist { name, description, kind: Some(PlaylistKind::Manual), ..Default::default() };
    let playlist_id = s
        .db
        .write(move |tx| {
            let id = create(tx, &req, None)?;
            insert_items(tx, &id, items, None, None)?;
            Ok(id)
        })
        .await?;
    if let Some(art) = remote.artwork_url.clone() {
        let s2 = s.clone();
        let pid = playlist_id.clone();
        if let Ok(stored) = crate::artwork::store_url(&s2, &art).await {
            let _ = s2
                .db
                .write(move |tx| {
                    tx.execute("UPDATE playlists SET cover_hash = ?2 WHERE id = ?1", params![pid, stored.hash])?;
                    Ok(())
                })
                .await;
        }
    }
    let mut downloads_queued = 0;
    if p.download_missing {
        for t in &missing {
            if crate::acquire::enqueue_remote_track(&s, t, Some(&ctx.id)).await.is_ok() {
                downloads_queued += 1;
            }
        }
    }
    Ok(Some(serde_json::to_value(ImportResult { playlist_id, total, in_library, streamable, unmatched, downloads_queued })?))
}

#[cfg(test)]
mod link_tests {
    use super::*;

    fn remote(provider: RemoteProvider, id: &str, artist: &str, title: &str) -> NewItem {
        NewItem::Remote(RemoteTrack {
            provider,
            id: id.into(),
            url: format!("https://example.org/{id}"),
            title: title.into(),
            artist: artist.into(),
            artists: vec![artist.into()],
            album: None,
            album_id: None,
            duration_ms: Some(200_000),
            artwork_url: None,
            isrc: None,
            track_number: None,
            disc_number: None,
            year: None,
            streamable: true,
            library_track_id: None,
        })
    }

    #[tokio::test]
    async fn remote_items_link_to_downloaded_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let (playlist, track) = s
            .db
            .write(|tx| {
                let now = time::now_ms();
                let (artist, album, track) = (ids::new_id(), ids::new_id(), ids::new_id());
                tx.execute(
                    "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, 'Gorillaz', 'gorillaz', 'Gorillaz', 'gorillaz', ?2, ?2)",
                    params![artist, now],
                )?;
                tx.execute(
                    "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at)
                     VALUES (?1, 'Demon Days', 'demon days', 'demon days', 'Gorillaz', ?2, ?2, ?2)",
                    params![album, now],
                )?;
                tx.execute(
                    "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
                     VALUES (?1, ?2, 'Feel Good Inc.', 'feel good inc', 'feel good inc', 'Gorillaz', ?1, ?3, ?3, ?3)",
                    params![track, album, now],
                )?;
                tx.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![track, artist])?;
                tx.execute(
                    "INSERT INTO sources (id, track_id, kind, provider, external_id, added_at) VALUES (?1, ?2, 'file', 'youtube', 'HyHNuVaZJ-k', ?3)",
                    params![ids::new_id(), track, now],
                )?;
                // Bandcamp: searched as `t:<album>:<track>`, stored by track id, titled "artist - title".
                let bc = ids::new_id();
                tx.execute(
                    "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
                     VALUES (?1, ?2, 'pianoid - urge to urinate', 'pianoid urge to urinate', 'x', 'pianoid', ?1, ?3, ?3, ?3)",
                    params![bc, album, now],
                )?;
                tx.execute(
                    "INSERT INTO sources (id, track_id, kind, provider, external_id, added_at) VALUES (?1, ?2, 'file', 'bandcamp', '720598766', ?3)",
                    params![ids::new_id(), bc, now],
                )?;
                let req = CreatePlaylist { name: "Imported".into(), kind: Some(PlaylistKind::Manual), ..Default::default() };
                let p = create(tx, &req, None)?;
                let items = vec![
                    remote(RemoteProvider::Youtube, "HyHNuVaZJ-k", "Gorillaz", "Feel Good Inc. (Official Video)"),
                    remote(RemoteProvider::Youtube, "not-downloaded", "Someone Else", "Another Song"),
                    remote(RemoteProvider::Bandcamp, "t:3013568375:720598766", "pianoid", "urge to urinate"),
                ];
                insert_items(tx, &p, items, None, None)?;
                Ok((p, track))
            })
            .await
            .unwrap();

        let linked = s.db.write(|tx| link_remote_items(tx)).await.unwrap();
        assert_eq!(linked, 2, "only the downloaded ones");
        let d = s.db.read(move |c| detail(c, &playlist)).await.unwrap();
        assert_eq!(d.items[0].track.as_ref().map(|t| t.id.clone()), Some(track));
        assert!(d.items[0].remote.is_none());
        assert!(d.items[1].track.is_none() && d.items[1].remote.is_some());
        assert!(d.items[2].track.is_some(), "Bandcamp linked by its track id");
        assert_eq!(s.db.write(|tx| link_remote_items(tx)).await.unwrap(), 0, "nothing left to link");
    }
}
