//! The music library: entities, edits, overrides, genres, tags, merging.

pub mod credits;
pub mod detail;
pub mod edit;
pub mod genres;
pub mod list;
pub mod merge;
pub mod summary;
pub mod tags;

use std::collections::{BTreeMap, HashSet};

use jammie_api::EntityType;
use jammie_core::{Error, Result};
use rusqlite::{Connection, OptionalExtension};

/// Table name for a library entity type.
pub fn table(et: EntityType) -> Result<&'static str> {
    Ok(match et {
        EntityType::Artist => "artists",
        EntityType::Album => "albums",
        EntityType::Track => "tracks",
        EntityType::Playlist => "playlists",
        EntityType::Tag => "tags",
        EntityType::Genre => "genres",
    })
}

pub fn et_str(et: EntityType) -> &'static str {
    match et {
        EntityType::Artist => "artist",
        EntityType::Album => "album",
        EntityType::Track => "track",
        EntityType::Playlist => "playlist",
        EntityType::Tag => "tag",
        EntityType::Genre => "genre",
    }
}

pub fn parse_et(s: &str) -> Result<EntityType> {
    Ok(match s {
        "artist" | "artists" => EntityType::Artist,
        "album" | "albums" => EntityType::Album,
        "track" | "tracks" => EntityType::Track,
        "playlist" | "playlists" => EntityType::Playlist,
        "tag" | "tags" => EntityType::Tag,
        "genre" | "genres" => EntityType::Genre,
        other => return Err(Error::invalid(format!("unknown entity type {other}"))),
    })
}

/// Only artists, albums and tracks carry ratings, tags, genres, overrides.
pub fn music_table(et: EntityType) -> Result<&'static str> {
    match et {
        EntityType::Artist | EntityType::Album | EntityType::Track => table(et),
        _ => Err(Error::invalid("operation only applies to artists, albums and tracks")),
    }
}

pub fn exists(c: &Connection, et: EntityType, id: &str) -> Result<bool> {
    let t = table(et)?;
    Ok(c.query_row(&format!("SELECT 1 FROM {t} WHERE id = ?1"), [id], |_| Ok(())).optional()?.is_some())
}

pub async fn exists_async(s: &crate::state::AppState, et: EntityType, id: &str) -> Result<bool> {
    let id = id.to_string();
    s.db.read(move |c| exists(c, et, &id)).await
}

pub fn ensure_exists(c: &Connection, et: EntityType, id: &str) -> Result<()> {
    if exists(c, et, id)? { Ok(()) } else { Err(Error::not_found(et_str(et))) }
}

/// Fields the user has overridden (enrichment must not touch them).
pub fn overridden(c: &Connection, et: &str, id: &str) -> Result<HashSet<String>> {
    let mut st = c.prepare_cached("SELECT field FROM field_overrides WHERE entity_type = ?1 AND entity_id = ?2")?;
    Ok(st.query_map([et, id], |r| r.get(0))?.collect::<Result<HashSet<String>, _>>()?)
}

pub fn provenance(c: &Connection, table: &str, id: &str) -> Result<BTreeMap<String, String>> {
    let s: Option<String> =
        c.query_row(&format!("SELECT provenance FROM {table} WHERE id = ?1"), [id], |r| r.get(0)).optional()?;
    Ok(s.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

/// Record where fields came from (`origin` = file | musicbrainz | user | youtube | …).
pub fn set_provenance(c: &Connection, table: &str, id: &str, fields: &[&str], origin: &str) -> Result<()> {
    if fields.is_empty() {
        return Ok(());
    }
    let mut p = provenance(c, table, id)?;
    for f in fields {
        p.insert((*f).to_string(), origin.to_string());
    }
    c.execute(&format!("UPDATE {table} SET provenance = ?1 WHERE id = ?2"), rusqlite::params![serde_json::to_string(&p)?, id])?;
    Ok(())
}

/// Song-group key: same song on different albums (and from different sources) shares it.
/// Built from the main artist and the cleaned title, keeping version markers so a live
/// recording doesn't merge with the studio version.
pub fn song_group(main_artist: &str, title: &str) -> String {
    use jammie_core::text;
    let clean = text::clean_title(title);
    let mut markers = text::version_markers(title);
    markers.retain(|m| m != "version");
    let base = format!("{}|{}|{}", text::artist_key(main_artist), text::match_key(&clean), markers.join(","));
    jammie_core::ids::sha256_hex(&base)[..20].to_string()
}
