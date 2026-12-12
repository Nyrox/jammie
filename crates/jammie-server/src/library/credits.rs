//! Artist lookup/creation and album/track credits.

use jammie_api::CreditInput;
use jammie_core::{Result, ids, text, time};
use rusqlite::{Connection, OptionalExtension, params};

/// U+FF0C, how yt-dlp joins several SoundCloud artists into one value.
const FULLWIDTH_COMMA: char = '，';

/// One credited artist as resolved during ingest/enrichment.
#[derive(Debug, Clone, Default)]
pub struct Credit {
    pub name: String,
    pub mbid: Option<String>,
    pub sort_name: Option<String>,
    pub join_phrase: String,
    pub featured: bool,
}

impl Credit {
    pub fn named(name: impl Into<String>) -> Self {
        Credit { name: name.into(), ..Default::default() }
    }
}

/// Display string for a list of credits ("A & B feat. C").
pub fn credit_string(credits: &[Credit]) -> String {
    let mains: Vec<&Credit> = credits.iter().filter(|c| !c.featured).collect();
    let feats: Vec<&Credit> = credits.iter().filter(|c| c.featured).collect();
    let mut out = String::new();
    for (i, c) in mains.iter().enumerate() {
        out.push_str(&c.name);
        if i + 1 < mains.len() {
            if c.join_phrase.is_empty() {
                out.push_str(if i + 2 == mains.len() { " & " } else { ", " });
            } else {
                out.push_str(&c.join_phrase);
            }
        }
    }
    if !feats.is_empty() {
        out.push_str(" feat. ");
        out.push_str(&feats.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    out
}

/// Build credits from tag data. Prefers the multi-valued ARTISTS tag; otherwise uses the display
/// string with `feat.` split out (we never split on `&` — "Simon & Garfunkel" is one artist).
pub fn credits_from_tags(display: Option<&str>, multi: &[String], mbids: &[String]) -> Vec<Credit> {
    let display = display.map(str::trim).filter(|s| !s.is_empty());
    // yt-dlp joins several SoundCloud artists with a full-width comma ("A， B") and hands them
    // over as one value. Unlike ",", no artist name contains "，", so it is safe to split on.
    let joined: Vec<String>;
    let multi = if multi.len() <= 1 && multi.first().map(String::as_str).or(display).is_some_and(|s| s.contains(FULLWIDTH_COMMA)) {
        joined = multi.first().map(String::as_str).or(display).unwrap_or_default().split(FULLWIDTH_COMMA).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        joined.as_slice()
    } else {
        multi
    };
    let mut out: Vec<Credit> = Vec::new();
    if multi.len() > 1 {
        let (_, feats) = display.map(text::split_featured).unwrap_or_default();
        let feat_keys: Vec<String> = feats.iter().map(|f| text::artist_key(f)).collect();
        for (i, n) in multi.iter().enumerate() {
            let featured = i > 0 && feat_keys.contains(&text::artist_key(n));
            out.push(Credit {
                name: n.trim().to_string(),
                mbid: mbids.get(i).cloned().filter(|m| ids::looks_like_mbid(m)),
                featured,
                ..Default::default()
            });
        }
    } else if let Some(d) = display {
        let (main, feats) = text::split_featured(d);
        out.push(Credit { name: main, mbid: mbids.first().cloned().filter(|m| ids::looks_like_mbid(m)), ..Default::default() });
        for f in feats {
            out.push(Credit { name: f, featured: true, ..Default::default() });
        }
    } else if let Some(n) = multi.first() {
        out.push(Credit { name: n.clone(), mbid: mbids.first().cloned(), ..Default::default() });
    }
    out.retain(|c| !c.name.is_empty());
    if out.is_empty() {
        out.push(Credit::named("Unknown Artist"));
    }
    out
}

/// Find an artist by MBID, then by normalised name (or alias); create when missing.
/// When a name matches several artists (namesakes), prefer the one without a conflicting MBID.
pub fn find_or_create_artist(c: &Connection, credit: &Credit) -> Result<String> {
    if let Some(mbid) = credit.mbid.as_deref().filter(|m| !m.is_empty()) {
        if let Some(id) = c
            .query_row("SELECT id FROM artists WHERE mbid = ?1", [mbid], |r| r.get::<_, String>(0))
            .optional()?
        {
            return Ok(id);
        }
    }
    let key = text::match_key(&credit.name);
    let mut st = c.prepare_cached("SELECT id, mbid FROM artists WHERE name_fold = ?1 ORDER BY created_at")?;
    let candidates: Vec<(String, Option<String>)> =
        st.query_map([&key], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let pick = match credit.mbid.as_deref() {
        Some(m) => candidates.iter().find(|(_, mb)| mb.is_none() || mb.as_deref() == Some(m)),
        None => candidates.first(),
    };
    if let Some((id, existing_mbid)) = pick {
        if existing_mbid.is_none() {
            if let Some(m) = &credit.mbid {
                c.execute("UPDATE artists SET mbid = ?1 WHERE id = ?2 AND mbid IS NULL", params![m, id])?;
            }
        }
        return Ok(id.clone());
    }
    // Alias match (other scripts / spellings recorded from MusicBrainz).
    if credit.mbid.is_none() {
        let alias_hit: Option<String> = c
            .query_row(
                "SELECT a.id FROM artists a, json_each(a.aliases) j WHERE jm_match_key(j.value) = ?1 LIMIT 1",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = alias_hit {
            return Ok(id);
        }
    }
    let id = ids::new_id();
    let now = time::now_ms();
    let sort_name = credit.sort_name.clone().unwrap_or_else(|| credit.name.clone());
    c.execute(
        "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, mbid, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![id, credit.name, key, sort_name, text::sort_key(&sort_name), credit.mbid, now],
    )?;
    Ok(id)
}

fn write_credits(c: &Connection, table: &str, key: &str, owner_id: &str, credits: &[Credit]) -> Result<Vec<String>> {
    c.execute(&format!("DELETE FROM {table} WHERE {key} = ?1"), [owner_id])?;
    let mut ids_out = Vec::new();
    for (pos, cr) in credits.iter().enumerate() {
        let artist_id = find_or_create_artist(c, cr)?;
        let role = if cr.featured { "featured" } else { "main" };
        c.execute(
            &format!("INSERT OR IGNORE INTO {table} ({key}, artist_id, position, join_phrase, role) VALUES (?1, ?2, ?3, ?4, ?5)"),
            params![owner_id, artist_id, pos as i64, cr.join_phrase, role],
        )?;
        ids_out.push(artist_id);
    }
    Ok(ids_out)
}

pub fn set_album_credits(c: &Connection, album_id: &str, credits: &[Credit]) -> Result<Vec<String>> {
    let ids = write_credits(c, "album_artists", "album_id", album_id, credits)?;
    c.execute(
        "UPDATE albums SET artist_credit = ?1, updated_at = ?2 WHERE id = ?3",
        params![credit_string(credits), time::now_ms(), album_id],
    )?;
    Ok(ids)
}

pub fn set_track_credits(c: &Connection, track_id: &str, credits: &[Credit]) -> Result<Vec<String>> {
    let ids = write_credits(c, "track_artists", "track_id", track_id, credits)?;
    c.execute(
        "UPDATE tracks SET artist_credit = ?1, updated_at = ?2 WHERE id = ?3",
        params![credit_string(credits), time::now_ms(), track_id],
    )?;
    Ok(ids)
}

/// Credits from user input (editor).
pub fn from_inputs(c: &Connection, inputs: &[CreditInput]) -> Result<Vec<Credit>> {
    let mut out = Vec::new();
    // MusicBrainz convention: the join phrase follows its artist; everyone after a
    // "feat."/"ft." joiner is a featured artist.
    let mut feat_mode = false;
    for i in inputs {
        let name = match &i.artist_id {
            Some(id) => c
                .query_row("SELECT name, mbid FROM artists WHERE id = ?1", [id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .optional()?,
            None => None,
        };
        let (name, mbid) = name.unwrap_or_else(|| (i.name.trim().to_string(), None));
        if name.is_empty() {
            continue;
        }
        out.push(Credit { name, mbid, sort_name: None, join_phrase: i.join_phrase.clone(), featured: feat_mode });
        let jp = i.join_phrase.to_lowercase();
        if jp.contains("feat") || jp.contains("ft.") || jp.contains("with") {
            feat_mode = true;
        }
    }
    if out.is_empty() {
        return Err(jammie_core::Error::invalid("at least one artist is required"));
    }
    Ok(out)
}

/// Main artist name of a credit list.
pub fn main_name(credits: &[Credit]) -> &str {
    credits.iter().find(|c| !c.featured).or(credits.first()).map(|c| c.name.as_str()).unwrap_or("Unknown Artist")
}

/// Load the stored credits of an album or track.
pub fn load(c: &Connection, table: &str, key: &str, owner_id: &str) -> Result<Vec<Credit>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT ar.name, ar.mbid, x.join_phrase, x.role FROM {table} x JOIN artists ar ON ar.id = x.artist_id
         WHERE x.{key} = ?1 ORDER BY CASE x.role WHEN 'main' THEN 0 ELSE 1 END, x.position"
    ))?;
    Ok(st
        .query_map([owner_id], |r| {
            Ok(Credit {
                name: r.get(0)?,
                mbid: r.get(1)?,
                sort_name: None,
                join_phrase: r.get(2)?,
                featured: r.get::<_, String>(3)? == "featured",
            })
        })?
        .collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credit_strings() {
        let c = vec![Credit::named("A"), Credit::named("B"), Credit { featured: true, ..Credit::named("C") }];
        assert_eq!(credit_string(&c), "A & B feat. C");
        let c = vec![Credit { join_phrase: " x ".into(), ..Credit::named("A") }, Credit::named("B")];
        assert_eq!(credit_string(&c), "A x B");
    }

    #[test]
    fn from_tags() {
        let c = credits_from_tags(Some("Simon & Garfunkel"), &[], &[]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, "Simon & Garfunkel");
        let c = credits_from_tags(Some("Daft Punk feat. Pharrell Williams"), &[], &[]);
        assert_eq!(c.len(), 2);
        assert!(c[1].featured);
        let c = credits_from_tags(Some("A feat. B"), &["A".into(), "B".into()], &[]);
        assert!(!c[0].featured && c[1].featured);
        let c = credits_from_tags(None, &[], &[]);
        assert_eq!(c[0].name, "Unknown Artist");
    }

    #[test]
    fn fullwidth_comma_separates_artists() {
        let names = |c: Vec<Credit>| c.into_iter().map(|c| c.name).collect::<Vec<_>>();
        // As yt-dlp delivers SoundCloud credits: one value, display and ARTISTS alike.
        let joined = "The Velvet Underground， Nico";
        assert_eq!(names(credits_from_tags(Some(joined), &[joined.into()], &[])), ["The Velvet Underground", "Nico"]);
        assert_eq!(names(credits_from_tags(Some("Hiiragi Magnetite ， Mayonazy"), &[], &[])), ["Hiiragi Magnetite", "Mayonazy"]);
        // An ordinary comma is part of names.
        assert_eq!(names(credits_from_tags(Some("Emerson, Lake & Palmer"), &[], &[])), ["Emerson, Lake & Palmer"]);
    }
}
