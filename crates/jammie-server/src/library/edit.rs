//! Manual edits. Every edited field is recorded in `field_overrides` (and provenance `user`)
//! so automatic enrichment never overwrites it.

use jammie_api::*;
use jammie_core::{Error, Result, ids, text, time};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::library::credits;
use crate::library::summary::album_type_str;
use crate::library::{set_provenance, song_group};

/// What an entity's fields held before a manual edit. The first override of a field keeps
/// this snapshot in `field_overrides.previous`, so reverting can put the automatic value back.
pub(crate) struct Before {
    row: serde_json::Map<String, Value>,
    origins: std::collections::BTreeMap<String, String>,
    credits: Option<Value>,
}

impl Before {
    pub(crate) fn load(c: &Connection, et: &str, id: &str) -> Result<Self> {
        use rusqlite::types::ValueRef;
        let (table, credit_table, key) = tables(et)?;
        let mut st = c.prepare_cached(&format!("SELECT * FROM {table} WHERE id = ?1"))?;
        let names: Vec<String> = st.column_names().into_iter().map(String::from).collect();
        let row = st
            .query_row([id], |r| {
                let mut m = serde_json::Map::new();
                for (i, n) in names.iter().enumerate() {
                    let v = match r.get_ref(i)? {
                        ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                        ValueRef::Integer(n) => Value::from(n),
                        ValueRef::Real(f) => Value::from(f),
                        ValueRef::Text(t) => Value::from(String::from_utf8_lossy(t).into_owned()),
                    };
                    m.insert(n.clone(), v);
                }
                Ok(m)
            })
            .optional()?
            .ok_or_else(|| Error::not_found(format!("{et} {id}")))?;
        let credits = match credit_table {
            Some(t) => Some(Value::Array(
                credits::load(c, t, key, id)?
                    .into_iter()
                    .map(|cr| serde_json::json!({ "name": cr.name, "mbid": cr.mbid, "join_phrase": cr.join_phrase, "featured": cr.featured }))
                    .collect(),
            )),
            None => None,
        };
        Ok(Before { row, origins: crate::library::provenance(c, table, id)?, credits })
    }

    /// `{"value", "origin", ...}` for one field, as stored in `field_overrides.previous`.
    fn previous(&self, field: &str) -> Value {
        let col = |k: &str| self.row.get(k).cloned().unwrap_or(Value::Null);
        let value = match field {
            "artists" => self.credits.clone().unwrap_or(Value::Null),
            "secondary_types" => col(field).as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Array(vec![])),
            "cover" => serde_json::json!({ "hash": col("cover_hash"), "color": col("cover_color") }),
            _ => col(field),
        };
        let mut out = serde_json::json!({ "value": value, "origin": self.origins.get(field) });
        if field == "bio" {
            out["bio_source"] = col("bio_source");
        }
        out
    }
}

fn tables(et: &str) -> Result<(&'static str, Option<&'static str>, &'static str)> {
    Ok(match et {
        "artist" => ("artists", None, ""),
        "album" => ("albums", Some("album_artists"), "album_id"),
        "track" => ("tracks", Some("track_artists"), "track_id"),
        _ => return Err(Error::invalid(format!("unknown entity type {et}"))),
    })
}

/// Record a manual edit. The `previous` snapshot is only written by the first edit of a field:
/// later edits keep it, so a revert always goes back to the automatic value.
pub(crate) fn record_override(c: &Connection, et: &str, id: &str, field: &str, value: Value, before: &Before) -> Result<()> {
    c.execute(
        "INSERT INTO field_overrides (entity_type, entity_id, field, value, previous, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(entity_type, entity_id, field) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![et, id, field, value.to_string(), before.previous(field).to_string(), time::now_ms()],
    )?;
    Ok(())
}

/// Remove an override without touching the value (used when an edit itself clears one).
pub fn clear_override(c: &Connection, et: &str, id: &str, field: &str) -> Result<bool> {
    Ok(c.execute(
        "DELETE FROM field_overrides WHERE entity_type = ?1 AND entity_id = ?2 AND field = ?3",
        params![et, id, field],
    )? > 0)
}

/// Revert a manual edit: restore the value the field had before it was first edited (with its
/// provenance) and hand the field back to automatic management. Overrides recorded without a
/// snapshot (before schema v3, or by enrichment) are just removed; the next enrichment decides.
/// Returns false if the field had no override.
pub fn revert_override(c: &Connection, et: &str, id: &str, field: &str) -> Result<bool> {
    let row: Option<Option<String>> = c
        .query_row(
            "SELECT previous FROM field_overrides WHERE entity_type = ?1 AND entity_id = ?2 AND field = ?3",
            params![et, id, field],
            |r| r.get(0),
        )
        .optional()?;
    let Some(previous) = row else { return Ok(false) };
    let Some(prev) = previous.and_then(|p| serde_json::from_str::<Value>(&p).ok()) else {
        clear_override(c, et, id, field)?;
        return Ok(true);
    };
    let value = prev.get("value").cloned().unwrap_or(Value::Null);
    let text = || match &value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let (table, _, _) = tables(et)?;
    match (et, field) {
        ("album" | "track", "artists") => {
            let restored: Vec<credits::Credit> = value
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| {
                            Some(credits::Credit {
                                name: v.get("name")?.as_str()?.to_string(),
                                mbid: v.get("mbid").and_then(Value::as_str).map(String::from),
                                sort_name: None,
                                join_phrase: v.get("join_phrase").and_then(Value::as_str).unwrap_or_default().to_string(),
                                featured: v.get("featured").and_then(Value::as_bool).unwrap_or(false),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !restored.is_empty() {
                if et == "album" {
                    for aid in credits::set_album_credits(c, id, &restored)? {
                        crate::library::genres::derive_artist(c, &aid)?;
                    }
                } else {
                    credits::set_track_credits(c, id, &restored)?;
                    regroup_track(c, id)?;
                }
            }
        }
        ("album", "cover") => {
            c.execute(
                "UPDATE albums SET cover_hash = ?1, cover_color = ?2, updated_at = ?3 WHERE id = ?4",
                params![value.get("hash").and_then(Value::as_str), value.get("color").and_then(Value::as_str), time::now_ms(), id],
            )?;
        }
        ("album", f) => {
            let mut p = AlbumPatch::default();
            match f {
                "title" => p.title = Some(text()),
                "album_type" => p.album_type = Some(crate::library::summary::parse_album_type(&text())),
                "secondary_types" => p.secondary_types = Some(serde_json::from_value(value.clone()).unwrap_or_default()),
                "release_date" => p.release_date = Some(text()),
                "label" => p.label = Some(text()),
                "catalog_number" => p.catalog_number = Some(text()),
                "country" => p.country = Some(text()),
                "comment" => p.comment = Some(text()),
                "mb_release_group_id" => p.mb_release_group_id = Some(text()),
                _ => {}
            }
            patch_album(c, id, &p)?;
        }
        ("track", f) => {
            let mut p = TrackPatch::default();
            let int = || value.as_i64().unwrap_or(0) as i32;
            match f {
                "title" => p.title = Some(text()),
                "disc_number" => p.disc_number = Some(int().max(1)),
                "track_number" => p.track_number = Some(int()),
                "bpm" => p.bpm = Some(value.as_f64().unwrap_or(0.0) as f32),
                "disc_title" => p.disc_title = Some(text()),
                "lyrics" => p.lyrics = Some(text()),
                "musical_key" => p.musical_key = Some(text()),
                "isrc" => p.isrc = Some(text()),
                "mb_recording_id" => p.mb_recording_id = Some(text()),
                _ => {}
            }
            patch_track(c, id, &p)?;
        }
        ("artist", f) => {
            let mut p = ArtistPatch::default();
            match f {
                "name" => p.name = Some(text()),
                "sort_name" => p.sort_name = Some(text()),
                "disambiguation" => p.disambiguation = Some(text()),
                "kind" => p.kind = Some(text()),
                "country" => p.country = Some(text()),
                "begin_date" => p.begin_date = Some(text()),
                "end_date" => p.end_date = Some(text()),
                "bio" => p.bio = Some(text()),
                "mbid" => p.mbid = Some(text()),
                _ => {}
            }
            patch_artist(c, id, &p)?;
            if f == "bio" {
                let src = prev.get("bio_source").and_then(Value::as_str);
                c.execute("UPDATE artists SET bio_source = ?1 WHERE id = ?2", params![src, id])?;
            }
        }
        _ => {}
    }
    // The patch above recorded the restored value as an override again; drop it and put the
    // original provenance back.
    clear_override(c, et, id, field)?;
    let mut prov = crate::library::provenance(c, table, id)?;
    match prev.get("origin").and_then(Value::as_str) {
        Some(o) => prov.insert(field.to_string(), o.to_string()),
        None => prov.remove(field),
    };
    c.execute(&format!("UPDATE {table} SET provenance = ?1 WHERE id = ?2"), params![serde_json::to_string(&prov)?, id])?;
    Ok(true)
}

/// `Some("")` → NULL, `Some(x)` → trimmed x.
fn opt_text(v: &str) -> Option<String> {
    let t = v.trim();
    if t.is_empty() { None } else { Some(t.to_string()) }
}

/// Regenerate the denormalised `artist_credit` strings after an artist rename.
pub fn refresh_credit_strings_for_artist(c: &Connection, artist_id: &str) -> Result<()> {
    let mut st = c.prepare("SELECT DISTINCT album_id FROM album_artists WHERE artist_id = ?1")?;
    let albums: Vec<String> = st.query_map([artist_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for a in albums {
        let cr = credits::load(c, "album_artists", "album_id", &a)?;
        c.execute("UPDATE albums SET artist_credit = ?1 WHERE id = ?2", params![credits::credit_string(&cr), a])?;
    }
    let mut st = c.prepare("SELECT DISTINCT track_id FROM track_artists WHERE artist_id = ?1")?;
    let tracks: Vec<String> = st.query_map([artist_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for t in tracks {
        let cr = credits::load(c, "track_artists", "track_id", &t)?;
        c.execute("UPDATE tracks SET artist_credit = ?1 WHERE id = ?2", params![credits::credit_string(&cr), t])?;
    }
    Ok(())
}

pub fn patch_artist(c: &Connection, id: &str, p: &ArtistPatch) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Artist, id)?;
    let before = Before::load(c, "artist", id)?;
    let now = time::now_ms();
    let mut fields: Vec<&str> = Vec::new();
    if let Some(name) = &p.name {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::invalid("artist name can't be empty"));
        }
        let has_sort_override: bool = c
            .query_row(
                "SELECT 1 FROM field_overrides WHERE entity_type = 'artist' AND entity_id = ?1 AND field = 'sort_name'",
                [id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        c.execute(
            "UPDATE artists SET name = ?1, name_fold = ?2, updated_at = ?3 WHERE id = ?4",
            params![name, text::match_key(name), now, id],
        )?;
        if !has_sort_override && p.sort_name.is_none() {
            c.execute("UPDATE artists SET sort_name = ?1, sort_key = ?2 WHERE id = ?3", params![name, text::sort_key(name), id])?;
        }
        record_override(c, "artist", id, "name", Value::from(name), &before)?;
        refresh_credit_strings_for_artist(c, id)?;
        fields.push("name");
    }
    if let Some(sn) = &p.sort_name {
        let sn = opt_text(sn);
        let name: String = c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get(0))?;
        let eff = sn.clone().unwrap_or(name);
        c.execute("UPDATE artists SET sort_name = ?1, sort_key = ?2, updated_at = ?3 WHERE id = ?4", params![eff, text::sort_key(&eff), now, id])?;
        if sn.is_some() {
            record_override(c, "artist", id, "sort_name", Value::from(eff), &before)?;
        } else {
            clear_override(c, "artist", id, "sort_name")?;
        }
        fields.push("sort_name");
    }
    let simple: [(&str, &Option<String>); 7] = [
        ("disambiguation", &p.disambiguation),
        ("kind", &p.kind),
        ("country", &p.country),
        ("begin_date", &p.begin_date),
        ("end_date", &p.end_date),
        ("bio", &p.bio),
        ("mbid", &p.mbid),
    ];
    for (field, val) in simple {
        if let Some(v) = val {
            let v = opt_text(v);
            if field == "mbid" {
                if let Some(m) = &v {
                    if !ids::looks_like_mbid(m) {
                        return Err(Error::invalid("not a MusicBrainz id"));
                    }
                    let other: Option<String> =
                        c.query_row("SELECT id FROM artists WHERE mbid = ?1 AND id != ?2", params![m, id], |r| r.get(0)).optional()?;
                    if other.is_some() {
                        return Err(Error::Conflict("another artist already has this MusicBrainz id — merge them instead".into()));
                    }
                }
            }
            c.execute(&format!("UPDATE artists SET {field} = ?1, updated_at = ?2 WHERE id = ?3"), params![v, now, id])?;
            if field == "bio" {
                c.execute("UPDATE artists SET bio_source = CASE WHEN ?1 IS NULL THEN NULL ELSE 'user' END WHERE id = ?2", params![v, id])?;
            }
            record_override(c, "artist", id, field, v.map(Value::from).unwrap_or(Value::Null), &before)?;
            fields.push(field);
        }
    }
    set_provenance(c, "artists", id, &fields, "user")
}

pub fn patch_album(c: &Connection, id: &str, p: &AlbumPatch) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Album, id)?;
    let before = Before::load(c, "album", id)?;
    let now = time::now_ms();
    let mut fields: Vec<&str> = Vec::new();
    if let Some(t) = &p.title {
        let t = t.trim();
        if t.is_empty() {
            return Err(Error::invalid("album title can't be empty"));
        }
        c.execute(
            "UPDATE albums SET title = ?1, title_fold = ?2, sort_key = ?3, updated_at = ?4 WHERE id = ?5",
            params![t, text::match_key(t), text::sort_key(t), now, id],
        )?;
        record_override(c, "album", id, "title", Value::from(t), &before)?;
        fields.push("title");
    }
    if let Some(a) = &p.artists {
        let cr = credits::from_inputs(c, a)?;
        let artist_ids = credits::set_album_credits(c, id, &cr)?;
        record_override(c, "album", id, "artists", serde_json::to_value(a)?, &before)?;
        fields.push("artists");
        for aid in artist_ids {
            crate::library::genres::derive_artist(c, &aid)?;
        }
    }
    if let Some(t) = p.album_type {
        c.execute("UPDATE albums SET album_type = ?1, updated_at = ?2 WHERE id = ?3", params![album_type_str(t), now, id])?;
        record_override(c, "album", id, "album_type", Value::from(album_type_str(t)), &before)?;
        fields.push("album_type");
    }
    if let Some(st) = &p.secondary_types {
        let v: Vec<String> = st.iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
        c.execute("UPDATE albums SET secondary_types = ?1, updated_at = ?2 WHERE id = ?3", params![serde_json::to_string(&v)?, now, id])?;
        record_override(c, "album", id, "secondary_types", serde_json::to_value(&v)?, &before)?;
        fields.push("secondary_types");
    }
    if let Some(d) = &p.release_date {
        let norm = opt_text(d).map(|d| time::normalize_date(&d).ok_or_else(|| Error::invalid("date must be YYYY, YYYY-MM or YYYY-MM-DD"))).transpose()?;
        let year = norm.as_deref().and_then(time::year_of);
        c.execute("UPDATE albums SET release_date = ?1, year = ?2, updated_at = ?3 WHERE id = ?4", params![norm, year, now, id])?;
        record_override(c, "album", id, "release_date", norm.map(Value::from).unwrap_or(Value::Null), &before)?;
        fields.push("release_date");
    }
    let simple: [(&str, &Option<String>); 5] = [
        ("label", &p.label),
        ("catalog_number", &p.catalog_number),
        ("country", &p.country),
        ("comment", &p.comment),
        ("mb_release_group_id", &p.mb_release_group_id),
    ];
    for (field, val) in simple {
        if let Some(v) = val {
            let v = opt_text(v);
            if field == "mb_release_group_id" && v.as_deref().is_some_and(|m| !ids::looks_like_mbid(m)) {
                return Err(Error::invalid("not a MusicBrainz id"));
            }
            c.execute(&format!("UPDATE albums SET {field} = ?1, updated_at = ?2 WHERE id = ?3"), params![v, now, id])?;
            record_override(c, "album", id, field, v.map(Value::from).unwrap_or(Value::Null), &before)?;
            fields.push(field);
        }
    }
    set_provenance(c, "albums", id, &fields, "user")
}

pub fn patch_track(c: &Connection, id: &str, p: &TrackPatch) -> Result<()> {
    crate::library::ensure_exists(c, EntityType::Track, id)?;
    let before = Before::load(c, "track", id)?;
    let now = time::now_ms();
    let mut fields: Vec<&str> = Vec::new();
    let mut regroup = false;
    if let Some(t) = &p.title {
        let t = t.trim();
        if t.is_empty() {
            return Err(Error::invalid("track title can't be empty"));
        }
        c.execute(
            "UPDATE tracks SET title = ?1, title_fold = ?2, sort_key = ?3, updated_at = ?4 WHERE id = ?5",
            params![t, text::match_key(t), text::sort_key(t), now, id],
        )?;
        record_override(c, "track", id, "title", Value::from(t), &before)?;
        fields.push("title");
        regroup = true;
    }
    if let Some(a) = &p.artists {
        let cr = credits::from_inputs(c, a)?;
        credits::set_track_credits(c, id, &cr)?;
        record_override(c, "track", id, "artists", serde_json::to_value(a)?, &before)?;
        fields.push("artists");
        regroup = true;
    }
    if let Some(d) = p.disc_number {
        if !(1..=999).contains(&d) {
            return Err(Error::invalid("disc number must be 1..999"));
        }
        c.execute("UPDATE tracks SET disc_number = ?1, updated_at = ?2 WHERE id = ?3", params![d, now, id])?;
        record_override(c, "track", id, "disc_number", Value::from(d), &before)?;
        fields.push("disc_number");
    }
    if let Some(n) = p.track_number {
        let v = if n <= 0 { None } else { Some(n) };
        c.execute("UPDATE tracks SET track_number = ?1, updated_at = ?2 WHERE id = ?3", params![v, now, id])?;
        record_override(c, "track", id, "track_number", v.map(Value::from).unwrap_or(Value::Null), &before)?;
        fields.push("track_number");
    }
    if let Some(b) = p.bpm {
        let v = if b <= 0.0 { None } else { Some(b as f64) };
        c.execute("UPDATE tracks SET bpm = ?1, updated_at = ?2 WHERE id = ?3", params![v, now, id])?;
        record_override(c, "track", id, "bpm", v.map(Value::from).unwrap_or(Value::Null), &before)?;
        fields.push("bpm");
    }
    let simple: [(&str, &Option<String>); 5] = [
        ("disc_title", &p.disc_title),
        ("lyrics", &p.lyrics),
        ("musical_key", &p.musical_key),
        ("isrc", &p.isrc),
        ("mb_recording_id", &p.mb_recording_id),
    ];
    for (field, val) in simple {
        if let Some(v) = val {
            let v = if field == "lyrics" { v.trim_end().to_string() } else { v.trim().to_string() };
            let v = if v.is_empty() { None } else { Some(v) };
            if field == "mb_recording_id" && v.as_deref().is_some_and(|m| !ids::looks_like_mbid(m)) {
                return Err(Error::invalid("not a MusicBrainz id"));
            }
            let v = if field == "isrc" { v.map(|s| s.to_ascii_uppercase().replace('-', "")) } else { v };
            c.execute(&format!("UPDATE tracks SET {field} = ?1, updated_at = ?2 WHERE id = ?3"), params![v, now, id])?;
            record_override(c, "track", id, field, v.map(Value::from).unwrap_or(Value::Null), &before)?;
            fields.push(field);
        }
    }
    if regroup {
        regroup_track(c, id)?;
    }
    set_provenance(c, "tracks", id, &fields, "user")
}

/// Recompute a track's song group from its current title and main artist.
pub fn regroup_track(c: &Connection, id: &str) -> Result<()> {
    let title: String = c.query_row("SELECT title FROM tracks WHERE id = ?1", [id], |r| r.get(0))?;
    let cr = credits::load(c, "track_artists", "track_id", id)?;
    let sg = song_group(credits::main_name(&cr), &title);
    c.execute("UPDATE tracks SET song_group = ?1 WHERE id = ?2 AND song_group != ?1", params![sg, id])?;
    Ok(())
}

pub fn set_rating(c: &Connection, et: EntityType, id: &str, rating: Option<u8>) -> Result<()> {
    let t = crate::library::music_table(et)?;
    if rating.is_some_and(|r| r > 10) {
        return Err(Error::invalid("rating must be 0..=10"));
    }
    let n = c.execute(
        &format!("UPDATE {t} SET rating = ?1, updated_at = ?2 WHERE id = ?3"),
        params![rating.map(|r| r as i64), time::now_ms(), id],
    )?;
    if n == 0 { Err(Error::not_found(crate::library::et_str(et))) } else { Ok(()) }
}

/// Returns whether the loved state actually changed.
pub fn set_loved(c: &Connection, et: EntityType, id: &str, loved: bool) -> Result<bool> {
    let t = crate::library::music_table(et)?;
    crate::library::ensure_exists(c, et, id)?;
    let n = if loved {
        c.execute(&format!("UPDATE {t} SET loved_at = ?1, updated_at = ?1 WHERE id = ?2 AND loved_at IS NULL"), params![time::now_ms(), id])?
    } else {
        c.execute(&format!("UPDATE {t} SET loved_at = NULL, updated_at = ?1 WHERE id = ?2 AND loved_at IS NOT NULL"), params![time::now_ms(), id])?
    };
    Ok(n > 0)
}

/// Bulk metadata edit across tracks (same patch for each).
pub fn bulk_patch_tracks(c: &Connection, ids_: &[String], p: &TrackPatch) -> Result<()> {
    if ids_.len() > 5000 {
        return Err(Error::invalid("too many tracks in one edit"));
    }
    if p.track_number.is_some() && ids_.len() > 1 {
        return Err(Error::invalid("track numbers can't be bulk edited"));
    }
    for id in ids_ {
        patch_track(c, id, p)?;
    }
    Ok(())
}

/// Parse a pasted link into (provider, external_id, canonical url).
pub fn parse_link(provider: &str, url: &str) -> Result<(String, String, String)> {
    let url = url.trim();
    let parsed = url::Url::parse(url).map_err(|_| Error::invalid("not a valid URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Error::invalid("only http(s) links are supported"));
    }
    let host = parsed.host_str().unwrap_or("").trim_start_matches("www.").to_ascii_lowercase();
    let provider = if provider.trim().is_empty() {
        match host.as_str() {
            h if h.ends_with("musicbrainz.org") => "musicbrainz",
            h if h.ends_with("bandcamp.com") => "bandcamp",
            h if h.ends_with("rateyourmusic.com") => "rym",
            h if h.ends_with("discogs.com") => "discogs",
            h if h.ends_with("spotify.com") => "spotify",
            h if h.ends_with("youtube.com") || h == "youtu.be" => "youtube",
            h if h.ends_with("soundcloud.com") => "soundcloud",
            h if h.ends_with("last.fm") => "lastfm",
            h if h.ends_with("wikipedia.org") => "wikipedia",
            h if h.ends_with("wikidata.org") => "wikidata",
            h if h.ends_with("deezer.com") => "deezer",
            _ => "homepage",
        }
        .to_string()
    } else {
        provider.trim().to_ascii_lowercase()
    };
    let external_id = if provider == "musicbrainz" {
        parsed
            .path_segments()
            .and_then(|mut s| s.find(|seg| ids::looks_like_mbid(seg)))
            .map(str::to_string)
            .ok_or_else(|| Error::invalid("MusicBrainz link without an id"))?
    } else {
        let mut u = parsed.clone();
        u.set_fragment(None);
        u.to_string().trim_end_matches('/').to_string()
    };
    Ok((provider, external_id, url.to_string()))
}

pub fn add_link(c: &Connection, et: EntityType, id: &str, provider: &str, url: &str) -> Result<ExternalLink> {
    crate::library::music_table(et)?;
    crate::library::ensure_exists(c, et, id)?;
    let (provider, external_id, url) = parse_link(provider, url)?;
    c.execute(
        "INSERT INTO external_links (entity_type, entity_id, provider, external_id, url, confidence, verified, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 1.0, 1, ?6)
         ON CONFLICT(entity_type, entity_id, provider, external_id) DO UPDATE SET url = excluded.url, verified = 1, confidence = 1.0",
        params![crate::library::et_str(et), id, provider, external_id, url, time::now_ms()],
    )?;
    if provider == "musicbrainz" {
        let col = match et {
            EntityType::Artist => Some(("artists", "mbid")),
            EntityType::Album => Some(("albums", "mb_release_group_id")),
            EntityType::Track => Some(("tracks", "mb_recording_id")),
            _ => None,
        };
        if let Some((t, col)) = col {
            let _ = c.execute(&format!("UPDATE {t} SET {col} = ?1, updated_at = ?2 WHERE id = ?3"), params![external_id, time::now_ms(), id]);
        }
    }
    Ok(ExternalLink { provider, external_id, url: Some(url), confidence: 1.0, verified: true })
}

pub fn remove_link(c: &Connection, et: EntityType, id: &str, provider: &str, external_id: &str) -> Result<()> {
    c.execute(
        "DELETE FROM external_links WHERE entity_type = ?1 AND entity_id = ?2 AND provider = ?3 AND external_id = ?4",
        params![crate::library::et_str(et), id, provider, external_id],
    )?;
    Ok(())
}

pub fn set_preferred_source(c: &Connection, track_id: &str, source_id: Option<&str>) -> Result<()> {
    c.execute("UPDATE sources SET preferred = 0 WHERE track_id = ?1 AND preferred = 1", [track_id])?;
    if let Some(s) = source_id {
        let n = c.execute("UPDATE sources SET preferred = 1 WHERE id = ?1 AND track_id = ?2", params![s, track_id])?;
        if n == 0 {
            return Err(Error::not_found("source"));
        }
    }
    Ok(())
}

/// Objects that became unreferenced and must be removed from storage after commit.
#[derive(Debug, Default)]
pub struct Garbage {
    pub object_keys: Vec<String>,
}

fn file_keys(c: &Connection, cond: &str, id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare(&format!("SELECT object_key FROM sources WHERE object_key IS NOT NULL AND {cond}"))?;
    Ok(st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

fn forget_entity(c: &Connection, et: &str, id: &str) -> Result<()> {
    for sql in [
        "DELETE FROM entity_tags WHERE entity_type = ?1 AND entity_id = ?2",
        "DELETE FROM entity_genres WHERE entity_type = ?1 AND entity_id = ?2",
        "DELETE FROM effective_genres WHERE entity_type = ?1 AND entity_id = ?2",
        "DELETE FROM external_links WHERE entity_type = ?1 AND entity_id = ?2",
        "DELETE FROM field_overrides WHERE entity_type = ?1 AND entity_id = ?2",
        "DELETE FROM match_candidates WHERE entity_type = ?1 AND entity_id = ?2",
        "DELETE FROM device_pins WHERE entity_type = ?1 AND entity_id = ?2",
    ] {
        c.execute(sql, params![et, id])?;
    }
    Ok(())
}

pub fn delete_source(c: &Connection, source_id: &str) -> Result<Garbage> {
    let mut g = Garbage::default();
    g.object_keys = file_keys(c, "id = ?1", source_id)?;
    let n = c.execute("DELETE FROM sources WHERE id = ?1", [source_id])?;
    if n == 0 {
        return Err(Error::not_found("source"));
    }
    Ok(g)
}

pub fn delete_track(c: &Connection, id: &str) -> Result<Garbage> {
    let album_id: String = c
        .query_row("SELECT album_id FROM tracks WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::not_found("track"))?;
    let mut g = Garbage::default();
    g.object_keys = file_keys(c, "track_id = ?1", id)?;
    forget_entity(c, "track", id)?;
    c.execute("DELETE FROM playlist_items WHERE track_id = ?1", [id])?;
    c.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
    let left: i64 = c.query_row("SELECT COUNT(*) FROM tracks WHERE album_id = ?1", [&album_id], |r| r.get(0))?;
    if left == 0 {
        forget_entity(c, "album", &album_id)?;
        c.execute("UPDATE remote_albums SET library_album_id = NULL WHERE library_album_id = ?1", [&album_id])?;
        c.execute("DELETE FROM albums WHERE id = ?1", [&album_id])?;
    }
    Ok(g)
}

pub fn delete_album(c: &Connection, id: &str) -> Result<Garbage> {
    crate::library::ensure_exists(c, EntityType::Album, id)?;
    let mut g = Garbage::default();
    let mut st = c.prepare("SELECT id FROM tracks WHERE album_id = ?1")?;
    let tracks: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for t in &tracks {
        g.object_keys.extend(file_keys(c, "track_id = ?1", t)?);
        forget_entity(c, "track", t)?;
        c.execute("DELETE FROM playlist_items WHERE track_id = ?1", [t])?;
    }
    c.execute("DELETE FROM tracks WHERE album_id = ?1", [id])?;
    forget_entity(c, "album", id)?;
    c.execute("UPDATE remote_albums SET library_album_id = NULL WHERE library_album_id = ?1", [id])?;
    c.execute("DELETE FROM albums WHERE id = ?1", [id])?;
    Ok(g)
}

/// Delete an artist: their albums are deleted, their credits on other tracks are removed.
pub fn delete_artist(c: &Connection, id: &str) -> Result<Garbage> {
    crate::library::ensure_exists(c, EntityType::Artist, id)?;
    let mut g = Garbage::default();
    let mut st = c.prepare(
        "SELECT album_id FROM album_artists WHERE artist_id = ?1 AND role = 'main'
           AND album_id NOT IN (SELECT album_id FROM album_artists WHERE role = 'main' AND artist_id != ?1)",
    )?;
    let albums: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for a in albums {
        g.object_keys.extend(delete_album(c, &a)?.object_keys);
    }
    // Tracks on other albums: drop the credit (keep the track) unless it was the only artist.
    let mut st = c.prepare("SELECT track_id FROM track_artists WHERE artist_id = ?1")?;
    let tracks: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for t in tracks {
        let others: i64 = c.query_row("SELECT COUNT(*) FROM track_artists WHERE track_id = ?1 AND artist_id != ?2", params![t, id], |r| r.get(0))?;
        if others == 0 {
            g.object_keys.extend(delete_track(c, &t)?.object_keys);
        } else {
            c.execute("DELETE FROM track_artists WHERE track_id = ?1 AND artist_id = ?2", params![t, id])?;
            let cr = credits::load(c, "track_artists", "track_id", &t)?;
            c.execute("UPDATE tracks SET artist_credit = ?1, updated_at = ?2 WHERE id = ?3", params![credits::credit_string(&cr), time::now_ms(), t])?;
        }
    }
    let mut st = c.prepare("SELECT album_id FROM album_artists WHERE artist_id = ?1")?;
    let albums: Vec<String> = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for a in albums {
        c.execute("DELETE FROM album_artists WHERE album_id = ?1 AND artist_id = ?2", params![a, id])?;
        let cr = credits::load(c, "album_artists", "album_id", &a)?;
        c.execute("UPDATE albums SET artist_credit = ?1, updated_at = ?2 WHERE id = ?3", params![credits::credit_string(&cr), time::now_ms(), a])?;
    }
    forget_entity(c, "artist", id)?;
    c.execute("DELETE FROM artists WHERE id = ?1", [id])?;
    Ok(g)
}

/// Remove artists that have no credits and nothing user-owned attached.
pub fn gc_artists(c: &Connection) -> Result<usize> {
    let n = c.execute(
        "DELETE FROM artists WHERE id NOT IN (SELECT artist_id FROM album_artists)
           AND id NOT IN (SELECT artist_id FROM track_artists)
           AND rating IS NULL AND loved_at IS NULL
           AND id NOT IN (SELECT entity_id FROM entity_tags WHERE entity_type = 'artist')
           AND id NOT IN (SELECT entity_id FROM field_overrides WHERE entity_type = 'artist')",
        [],
    )?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::credits::Credit;

    fn seed(c: &Connection) -> (String, String) {
        let now = time::now_ms();
        let album = ids::new_id();
        c.execute(
            "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, label, provenance, added_at, created_at, updated_at)
             VALUES (?1, '桜吹雪', ?2, ?2, '宇多田ヒカリ', 'Orig Label', '{\"title\":\"file\"}', ?3, ?3, ?3)",
            params![album, text::match_key("桜吹雪"), now],
        )
        .unwrap();
        credits::set_album_credits(c, &album, &[Credit::named("宇多田ヒカリ")]).unwrap();
        let t = ids::new_id();
        c.execute(
            "INSERT INTO tracks (id, album_id, disc_number, track_number, title, title_fold, sort_key, artist_credit, duration_ms, song_group, added_at, created_at, updated_at)
             VALUES (?1, ?2, 1, 3, 'Björk’s Song', 'bjork song', 'bjork song', '宇多田ヒカリ', 1000, ?1, ?3, ?3, ?3)",
            params![t, album, now],
        )
        .unwrap();
        credits::set_track_credits(c, &t, &[Credit::named("宇多田ヒカリ")]).unwrap();
        (album, t)
    }

    #[tokio::test]
    async fn revert_restores_the_value_before_the_first_edit() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (album, track) = seed(tx);
            let title = |tx: &Connection| -> String { tx.query_row("SELECT title FROM albums WHERE id = ?1", [&album], |r| r.get(0)).unwrap() };

            // Two edits in a row: the revert goes back to the automatic value, not the first edit.
            patch_album(tx, &album, &AlbumPatch { title: Some("Edit 1".into()), label: Some(String::new()), ..Default::default() })?;
            patch_album(tx, &album, &AlbumPatch { title: Some("Edit 2".into()), ..Default::default() })?;
            assert_eq!(title(tx), "Edit 2");
            assert!(revert_override(tx, "album", &album, "title")?);
            assert_eq!(title(tx), "桜吹雪");
            let fold: String = tx.query_row("SELECT title_fold FROM albums WHERE id = ?1", [&album], |r| r.get(0))?;
            assert_eq!(fold, text::match_key("桜吹雪"));
            let prov = crate::library::provenance(tx, "albums", &album)?;
            assert_eq!(prov.get("title").map(String::as_str), Some("file"));
            assert!(!crate::library::overridden(tx, "album", &album)?.contains("title"));
            // Untouched by the title revert.
            assert!(crate::library::overridden(tx, "album", &album)?.contains("label"));
            assert!(revert_override(tx, "album", &album, "label")?);
            let label: Option<String> = tx.query_row("SELECT label FROM albums WHERE id = ?1", [&album], |r| r.get(0))?;
            assert_eq!(label.as_deref(), Some("Orig Label"));
            assert!(!revert_override(tx, "album", &album, "label")?, "nothing left to revert");

            // Credits come back too, and the song group follows the restored main artist.
            regroup_track(tx, &track)?;
            let group_auto: String = tx.query_row("SELECT song_group FROM tracks WHERE id = ?1", [&track], |r| r.get(0))?;
            patch_track(
                tx,
                &track,
                &TrackPatch {
                    artists: Some(vec![CreditInput { artist_id: None, name: "Someone Else".into(), join_phrase: String::new() }]),
                    track_number: Some(0),
                    ..Default::default()
                },
            )?;
            let credit: String = tx.query_row("SELECT artist_credit FROM tracks WHERE id = ?1", [&track], |r| r.get(0))?;
            assert_eq!(credit, "Someone Else");
            assert!(revert_override(tx, "track", &track, "artists")?);
            assert!(revert_override(tx, "track", &track, "track_number")?);
            let (credit, n, group): (String, Option<i64>, String) =
                tx.query_row("SELECT artist_credit, track_number, song_group FROM tracks WHERE id = ?1", [&track], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            assert_eq!(credit, "宇多田ヒカリ");
            assert_eq!(n, Some(3));
            assert_eq!(group, group_auto);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn legacy_override_without_snapshot_is_just_removed() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (album, _) = seed(tx);
            crate::enrich::record_override(tx, "album", &album, "title", Value::from("桜吹雪"))?;
            assert!(revert_override(tx, "album", &album, "title")?);
            assert!(!crate::library::overridden(tx, "album", &album)?.contains("title"));
            Ok(())
        })
        .await
        .unwrap();
    }
}
