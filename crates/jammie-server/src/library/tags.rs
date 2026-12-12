//! User tags ("summer", "workout", "to review" …) applicable to artists, albums and tracks.

use jammie_api::{Tag, TagDetail, TagRef};
use jammie_core::{Error, Result, ids, text, time};
use rusqlite::{Connection, OptionalExtension, params};

use crate::library::summary;

const TAG_SELECT: &str = "SELECT t.id, t.name, t.color, t.created_at,
    (SELECT COUNT(*) FROM entity_tags e WHERE e.tag_id = t.id AND e.entity_type = 'artist'),
    (SELECT COUNT(*) FROM entity_tags e WHERE e.tag_id = t.id AND e.entity_type = 'album'),
    (SELECT COUNT(*) FROM entity_tags e WHERE e.tag_id = t.id AND e.entity_type = 'track')
  FROM tags t";

fn row_to_tag(r: &rusqlite::Row) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: r.get(0)?,
        name: r.get(1)?,
        color: r.get(2)?,
        created_at: r.get(3)?,
        artist_count: r.get(4)?,
        album_count: r.get(5)?,
        track_count: r.get(6)?,
    })
}

fn valid_color(c: &str) -> bool {
    let c = c.trim();
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

pub fn list(c: &Connection) -> Result<Vec<Tag>> {
    let mut st = c.prepare(&format!("{TAG_SELECT} ORDER BY t.name_fold"))?;
    Ok(st.query_map([], row_to_tag)?.collect::<Result<_, _>>()?)
}

pub fn get(c: &Connection, id: &str) -> Result<Tag> {
    c.query_row(&format!("{TAG_SELECT} WHERE t.id = ?1"), [id], row_to_tag).optional()?.ok_or_else(|| Error::not_found("tag"))
}

/// Find a tag by (folded) name or create it.
pub fn ensure(c: &Connection, name: &str, color: Option<&str>) -> Result<String> {
    let name = text::collapse_whitespace(name.trim());
    if name.is_empty() {
        return Err(Error::invalid("tag name required"));
    }
    if name.chars().count() > 64 {
        return Err(Error::invalid("tag names are limited to 64 characters"));
    }
    let fold = text::fold(&name);
    if let Some(id) = c.query_row("SELECT id FROM tags WHERE name_fold = ?1", [&fold], |r| r.get::<_, String>(0)).optional()? {
        return Ok(id);
    }
    let id = ids::new_id();
    let now = time::now_ms();
    let color = color.filter(|c| valid_color(c));
    c.execute(
        "INSERT INTO tags (id, name, name_fold, color, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![id, name, fold, color, now],
    )?;
    Ok(id)
}

pub fn create(c: &Connection, name: &str, color: Option<&str>) -> Result<Tag> {
    if color.is_some_and(|c| !valid_color(c)) {
        return Err(Error::invalid("color must be #rrggbb"));
    }
    let id = ensure(c, name, color)?;
    get(c, &id)
}

pub fn update(c: &Connection, id: &str, name: Option<&str>, color: Option<&str>) -> Result<Tag> {
    get(c, id)?;
    if let Some(n) = name {
        let n = text::collapse_whitespace(n.trim());
        if n.is_empty() {
            return Err(Error::invalid("tag name required"));
        }
        let fold = text::fold(&n);
        let clash: Option<String> =
            c.query_row("SELECT id FROM tags WHERE name_fold = ?1 AND id != ?2", params![fold, id], |r| r.get(0)).optional()?;
        if clash.is_some() {
            return Err(Error::Conflict(format!("a tag named \"{n}\" already exists (merge instead)")));
        }
        c.execute("UPDATE tags SET name = ?1, name_fold = ?2, updated_at = ?3 WHERE id = ?4", params![n, fold, time::now_ms(), id])?;
        // Entities carrying the tag are re-indexed for search.
        c.execute("INSERT OR IGNORE INTO search_dirty SELECT entity_type, entity_id FROM entity_tags WHERE tag_id = ?1", [id])?;
    }
    if let Some(col) = color {
        if !col.is_empty() && !valid_color(col) {
            return Err(Error::invalid("color must be #rrggbb"));
        }
        c.execute("UPDATE tags SET color = NULLIF(?1, ''), updated_at = ?2 WHERE id = ?3", params![col, time::now_ms(), id])?;
    }
    get(c, id)
}

pub fn delete(c: &Connection, id: &str) -> Result<()> {
    get(c, id)?;
    c.execute("INSERT OR IGNORE INTO search_dirty SELECT entity_type, entity_id FROM entity_tags WHERE tag_id = ?1", [id])?;
    c.execute("DELETE FROM entity_tags WHERE tag_id = ?1", [id])?;
    c.execute("DELETE FROM tags WHERE id = ?1", [id])?;
    Ok(())
}

pub fn merge(c: &Connection, into: &str, from: &[String]) -> Result<Tag> {
    get(c, into)?;
    for f in from.iter().filter(|f| *f != into) {
        c.execute(
            "INSERT OR IGNORE INTO entity_tags (tag_id, entity_type, entity_id, created_at)
             SELECT ?1, entity_type, entity_id, created_at FROM entity_tags WHERE tag_id = ?2",
            params![into, f],
        )?;
        c.execute("DELETE FROM entity_tags WHERE tag_id = ?1", [f])?;
        c.execute("DELETE FROM tags WHERE id = ?1", [f])?;
    }
    get(c, into)
}

/// Replace an entity's tags with `names` (unknown names are created).
pub fn set_for(c: &Connection, et: &str, id: &str, names: &[String]) -> Result<Vec<TagRef>> {
    let mut wanted = Vec::new();
    for n in names {
        if !n.trim().is_empty() {
            wanted.push(ensure(c, n, None)?);
        }
    }
    wanted.sort();
    wanted.dedup();
    let mut st = c.prepare("SELECT tag_id FROM entity_tags WHERE entity_type = ?1 AND entity_id = ?2")?;
    let current: Vec<String> = st.query_map(params![et, id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let now = time::now_ms();
    for t in current.iter().filter(|t| !wanted.contains(t)) {
        c.execute("DELETE FROM entity_tags WHERE tag_id = ?1 AND entity_type = ?2 AND entity_id = ?3", params![t, et, id])?;
    }
    for t in wanted.iter().filter(|t| !current.contains(t)) {
        c.execute(
            "INSERT OR IGNORE INTO entity_tags (tag_id, entity_type, entity_id, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![t, et, id, now],
        )?;
    }
    c.execute("INSERT OR IGNORE INTO search_dirty VALUES (?1, ?2)", params![et, id])?;
    summary::tag_refs(c, et, id)
}

/// Add/remove a single tag on many entities (bulk actions from multi-select).
pub fn apply_bulk(c: &Connection, tag_name: &str, et: &str, ids_: &[String], remove: bool) -> Result<()> {
    let tag = ensure(c, tag_name, None)?;
    let now = time::now_ms();
    for id in ids_ {
        if remove {
            c.execute("DELETE FROM entity_tags WHERE tag_id = ?1 AND entity_type = ?2 AND entity_id = ?3", params![tag, et, id])?;
        } else {
            c.execute(
                "INSERT OR IGNORE INTO entity_tags (tag_id, entity_type, entity_id, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![tag, et, id, now],
            )?;
        }
        c.execute("INSERT OR IGNORE INTO search_dirty VALUES (?1, ?2)", params![et, id])?;
    }
    Ok(())
}

pub fn detail(c: &Connection, id: &str) -> Result<TagDetail> {
    let tag = get(c, id)?;
    let ids_for = |et: &str| -> Result<Vec<String>> {
        let mut st = c.prepare("SELECT entity_id FROM entity_tags WHERE tag_id = ?1 AND entity_type = ?2 ORDER BY created_at DESC LIMIT 500")?;
        Ok(st.query_map(params![id, et], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?)
    };
    Ok(TagDetail {
        artists: summary::artist_summaries(c, &ids_for("artist")?)?,
        albums: summary::album_summaries(c, &ids_for("album")?)?,
        tracks: summary::track_summaries(c, &ids_for("track")?)?,
        tag,
    })
}
