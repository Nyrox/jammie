//! Artist lookup/creation and album/track credits.

use jammie_api::CreditInput;
use jammie_core::{Result, ids, text, time};
use rusqlite::{Connection, OptionalExtension, params};

/// U+FF0C, how yt-dlp joins several SoundCloud artists into one value.
const FULLWIDTH_COMMA: char = '，';

/// ", with ", how streaming services credit a collaboration ("Charli xcx, with lorde").
const WITH_JOIN: &str = ", with ";

/// Split "A, with B" into ["A", "B"] (case-insensitive "with"; a name never contains ", with ").
fn split_with(s: &str) -> Vec<String> {
    let lower = s.to_lowercase();
    if lower.len() != s.len() {
        // Lowercasing changed byte offsets: split on the common spellings only.
        return s.split(WITH_JOIN).flat_map(|p| p.split(", With ")).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    }
    let mut out = Vec::new();
    let mut start = 0;
    while let Some(i) = lower[start..].find(WITH_JOIN) {
        out.push(s[start..start + i].trim().to_string());
        start += i + WITH_JOIN.len();
    }
    out.push(s[start..].trim().to_string());
    out.retain(|p| !p.is_empty());
    out
}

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
        // "A, with B" is two artists; keep the joiner so the credit still reads the same.
        let parts = split_with(&main);
        let n = parts.len();
        for (i, name) in parts.into_iter().enumerate() {
            let mbid = if i == 0 { mbids.first().cloned().filter(|m| ids::looks_like_mbid(m)) } else { None };
            out.push(Credit { name, mbid, join_phrase: if i + 1 < n { WITH_JOIN.into() } else { String::new() }, ..Default::default() });
        }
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

/// Credits of an album or track, in order (`table`: album_artists / track_artists).
fn current_credits(c: &Connection, table: &str, key: &str, owner: &str) -> Result<Vec<(String, Credit)>> {
    let mut st = c.prepare(&format!(
        "SELECT a.id, a.name, a.mbid, x.join_phrase, x.role FROM {table} x JOIN artists a ON a.id = x.artist_id WHERE x.{key} = ?1 ORDER BY x.position"
    ))?;
    let rows = st.query_map([owner], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Credit { name: r.get(1)?, mbid: r.get(2)?, join_phrase: r.get::<_, Option<String>>(3)?.unwrap_or_default(), featured: r.get::<_, String>(4)? == "featured", ..Default::default() },
        ))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// Separators a credit display string uses between artists, most specific first.
const JOINERS: [&str; 5] = [", with ", " & ", " x ", " / ", ", "];

/// Split a joined artist name into its parts, each with the separator that follows it.
fn split_joined(name: &str) -> Vec<(String, String)> {
    let mut parts = vec![(name.to_string(), String::new())];
    for j in JOINERS {
        parts = parts
            .into_iter()
            .flat_map(|(p, after)| {
                let lower = p.to_lowercase();
                if lower.len() != p.len() || !lower.contains(j) {
                    return vec![(p, after)];
                }
                let mut out = Vec::new();
                let mut start = 0;
                while let Some(i) = lower[start..].find(j) {
                    out.push((p[start..start + i].trim().to_string(), j.to_string()));
                    start += i + j.len();
                }
                out.push((p[start..].trim().to_string(), after));
                out
            })
            .collect();
    }
    parts.retain(|(p, _)| !p.is_empty());
    parts
}

/// Repair artists that stand for several people under one name ("Ninajirachi & Porter
/// Robinson", "Charli xcx, with lorde"), created from download tags.
///
/// - With a MusicBrainz id: identification handed the id of one of them to the joined artist,
///   which was then enriched as that person. The part its own aliases name (MusicBrainz
///   spellings) tells which: the artist is renamed to it, keeping the id, and a plain duplicate
///   is merged in. Real groups ("Emerson, Lake & Palmer") have no such part and are left alone.
/// - Without an id: split when every part is an artist of its own in the library, or the
///   name says ", with ", or one part is an artist of its own and no other part is a backing band
///   ("Kanye West & Lil Pump" with Kanye West in the library; not "Bob Marley & The Wailers").
///
/// Tracks and albums that came from tags (not identified) and don't credit the other people yet
/// gain them; identified ones already credit them separately. Returns the albums that gained
/// artists.
pub fn repair_with_joined_artists(c: &Connection) -> Result<Vec<String>> {
    let candidates: Vec<(String, String, Option<String>, String)> = {
        let mut st = c.prepare(
            "SELECT id, name, mbid, aliases FROM artists
             WHERE instr(lower(name), ', with ') > 0 OR instr(name, ' & ') > 0 OR instr(lower(name), ' x ') > 0
                OR instr(name, ' / ') > 0 OR instr(name, ', ') > 0",
        )?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<std::result::Result<_, _>>()?
    };
    let mut albums_changed: Vec<String> = Vec::new();
    for (artist_id, name, mbid, aliases) in candidates {
        let parts = split_joined(&name);
        if parts.len() < 2 {
            continue;
        }
        let alias_keys: Vec<String> = serde_json::from_str::<Vec<String>>(&aliases).unwrap_or_default().iter().map(|a| text::artist_key(a)).collect();
        let is_alias = |p: &str| {
            let k = text::artist_key(p);
            !k.is_empty() && alias_keys.contains(&k)
        };
        let exists_alone = |p: &str| -> Result<bool> {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM artists a WHERE a.name_fold = ?1 AND a.id != ?2
                   AND (EXISTS(SELECT 1 FROM track_artists WHERE artist_id = a.id) OR EXISTS(SELECT 1 FROM album_artists WHERE artist_id = a.id)))",
                params![text::match_key(p), artist_id],
                |r| r.get(0),
            )?)
        };
        // Who it really is (`lead`), and who else the name mentions.
        let (lead, others): (String, Vec<(String, String)>) = if mbid.is_some() {
            // Its own MusicBrainz name is the whole thing ("Emerson Lake & Palmer"): a real group.
            if alias_keys.contains(&text::artist_key(&name)) {
                continue;
            }
            // The part its aliases name; else the one part whose companions are credited beside
            // it ("Kill Bill x Rav" next to Rav is Kill Bill).
            let by_alias = parts.iter().position(|(p, _)| is_alias(p));
            let by_companions = || -> Result<Option<usize>> {
                let mut beside: Vec<Vec<String>> = Vec::new();
                for (table, key) in [("track_artists", "track_id"), ("album_artists", "album_id")] {
                    let owners: Vec<String> = {
                        let mut st = c.prepare(&format!("SELECT DISTINCT {key} FROM {table} WHERE artist_id = ?1"))?;
                        st.query_map([&artist_id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
                    };
                    for o in owners {
                        beside.push(current_credits(c, table, key, &o)?.into_iter().filter(|(id, _)| *id != artist_id).map(|(_, cr)| text::artist_key(&cr.name)).collect());
                    }
                }
                let fits: Vec<usize> = (0..parts.len())
                    .filter(|&i| {
                        beside.iter().any(|b| parts.iter().enumerate().filter(|(j, _)| *j != i).all(|(_, (p, _))| b.contains(&text::artist_key(p))))
                    })
                    .collect();
                Ok((fits.len() == 1).then(|| fits[0]))
            };
            let i = match by_alias {
                Some(i) => i,
                None => match by_companions()? {
                    Some(i) => i,
                    None => continue,
                },
            };
            let others = parts.iter().enumerate().filter(|(j, (p, _))| *j != i && !is_alias(p)).map(|(_, x)| x.clone()).collect();
            (parts[i].0.clone(), others)
        } else {
            let with = name.to_lowercase().contains(WITH_JOIN);
            let mut all_exist = true;
            let mut any_exists = false;
            for (p, _) in &parts {
                let e = exists_alone(p)?;
                all_exist &= e;
                any_exists |= e;
            }
            let band = parts.iter().skip(1).any(|(p, _)| p.to_lowercase().starts_with("the "));
            if !(with || all_exist || (any_exists && !band)) {
                continue;
            }
            (parts[0].0.clone(), parts[1..].to_vec())
        };
        // Joiner between the lead and the first other artist, as the name had it.
        let lead_join = parts.iter().find(|(p, _)| *p == lead).map(|(_, j)| j.clone()).filter(|j| !j.is_empty()).unwrap_or_else(|| " & ".into());

        let mut owners: Vec<(&str, &str, &str, String, bool)> = Vec::new();
        for (table, key, owner_table, identified) in [
            ("track_artists", "track_id", "tracks", "mb_recording_id IS NOT NULL"),
            ("album_artists", "album_id", "albums", "mb_release_id IS NOT NULL"),
        ] {
            let ids_: Vec<(String, bool)> = {
                let mut st = c.prepare(&format!(
                    "SELECT DISTINCT x.{key}, o.{identified} FROM {table} x JOIN {owner_table} o ON o.id = x.{key} WHERE x.artist_id = ?1"
                ))?;
                st.query_map([&artist_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?
            };
            for (owner, identified) in ids_ {
                let credited: Vec<String> = current_credits(c, table, key, &owner)?.into_iter().map(|(_, cr)| text::artist_key(&cr.name)).collect();
                let lacks_others = others.iter().any(|(o, _)| !credited.contains(&text::artist_key(o)));
                owners.push((table, key, owner_table, owner, lacks_others && (mbid.is_none() || !identified)));
            }
        }
        if mbid.is_some() {
            let key = text::match_key(&lead);
            let mut list: Vec<String> = serde_json::from_str(&aliases).unwrap_or_default();
            if !list.contains(&name) {
                list.push(name.clone());
            }
            c.execute(
                "UPDATE artists SET name = ?2, name_fold = ?3, sort_name = CASE WHEN sort_name = ?4 THEN ?2 ELSE sort_name END,
                   sort_key = CASE WHEN sort_name = ?4 THEN ?5 ELSE sort_key END, aliases = ?6, updated_at = ?7 WHERE id = ?1",
                params![artist_id, lead, key, name, text::sort_key(&lead), serde_json::to_string(&list)?, time::now_ms()],
            )?;
            let dupes: Vec<String> = {
                let mut st = c.prepare("SELECT id FROM artists WHERE name_fold = ?1 AND id != ?2 AND (mbid IS NULL OR mbid = ?3)")?;
                st.query_map(params![key, artist_id, mbid], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
            };
            if !dupes.is_empty() {
                crate::library::merge::merge_artists(c, &artist_id, &dupes)?;
            }
        }
        for (table, key, owner_table, owner, add) in owners {
            let new: Vec<Credit> = current_credits(c, table, key, &owner)?
                .into_iter()
                .flat_map(|(id, cr)| {
                    if id != artist_id {
                        return vec![cr];
                    }
                    let mut v = vec![Credit {
                        name: lead.clone(),
                        mbid: mbid.clone(),
                        join_phrase: if add { lead_join.clone() } else { cr.join_phrase.clone() },
                        featured: cr.featured,
                        sort_name: None,
                    }];
                    if add {
                        let n = others.len();
                        for (i, (o, j)) in others.iter().enumerate() {
                            let jp = if i + 1 < n { if j.is_empty() { " & ".to_string() } else { j.clone() } } else { cr.join_phrase.clone() };
                            v.push(Credit { name: o.clone(), join_phrase: jp, featured: cr.featured, ..Default::default() });
                        }
                    }
                    v
                })
                .collect();
            if owner_table == "tracks" {
                set_track_credits(c, &owner, &new)?;
            } else {
                set_album_credits(c, &owner, &new)?;
                if add {
                    albums_changed.push(owner.clone());
                }
            }
        }
        if mbid.is_none() {
            // Nothing credits it now: fold it into the lead artist.
            let into = find_or_create_artist(c, &Credit::named(lead.clone()))?;
            if into != artist_id {
                crate::library::merge::merge_artists(c, &into, std::slice::from_ref(&artist_id))?;
            }
        }
        tracing::info!(artist = %name, into = %lead, "repaired an artist that joined several people");
    }
    albums_changed.sort();
    albums_changed.dedup();
    Ok(albums_changed)
}

/// Repair artists created before credits were split on the full-width comma: every album and
/// track crediting "A， B" credits A and B instead, and the joined artist is folded away (without
/// handing its name or MusicBrainz id, which may belong to only one of them, to anyone).
/// Returns the albums whose credits changed (to identify them again).
pub fn repair_joined_artists(c: &Connection) -> Result<Vec<String>> {
    let joined: Vec<(String, String)> = {
        let mut st = c.prepare("SELECT id, name FROM artists WHERE instr(name, '，') > 0")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?
    };
    let mut albums_changed: Vec<String> = Vec::new();
    for (artist_id, name) in joined {
        let parts: Vec<String> = name.split(FULLWIDTH_COMMA).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if parts.len() < 2 {
            continue;
        }
        for (table, key, owner_table) in [("track_artists", "track_id", "tracks"), ("album_artists", "album_id", "albums")] {
            let owners: Vec<String> = {
                let mut st = c.prepare(&format!("SELECT DISTINCT {key} FROM {table} WHERE artist_id = ?1"))?;
                st.query_map([&artist_id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
            };
            for owner in owners {
                let new: Vec<Credit> = current_credits(c, table, key, &owner)?
                    .into_iter()
                    .flat_map(|(id, cr)| {
                        if id == artist_id {
                            parts.iter().map(|p| Credit { name: p.clone(), featured: cr.featured, ..Default::default() }).collect::<Vec<_>>()
                        } else {
                            vec![cr]
                        }
                    })
                    .collect();
                if owner_table == "tracks" {
                    set_track_credits(c, &owner, &new)?;
                } else {
                    set_album_credits(c, &owner, &new)?;
                    albums_changed.push(owner.clone());
                }
                c.execute(&format!("UPDATE {owner_table} SET artist_credit = ?1, updated_at = ?2 WHERE id = ?3"), params![credit_string(&new), time::now_ms(), owner])?;
            }
        }
        // Nothing credits it now; move whatever else hangs off it to the first artist.
        c.execute("UPDATE artists SET mbid = NULL, aliases = '[]' WHERE id = ?1", [&artist_id])?;
        let into = find_or_create_artist(c, &Credit::named(parts[0].clone()))?;
        crate::library::merge::merge_artists(c, &into, std::slice::from_ref(&artist_id))?;
        let aliases: String = c.query_row("SELECT aliases FROM artists WHERE id = ?1", [&into], |r| r.get(0))?;
        let mut list: Vec<String> = serde_json::from_str(&aliases).unwrap_or_default();
        list.retain(|a| a != &name);
        c.execute("UPDATE artists SET aliases = ?1 WHERE id = ?2", params![serde_json::to_string(&list)?, into])?;
        tracing::info!(artist = %name, into = ?parts, "split a joined artist credit");
    }
    albums_changed.sort();
    albums_changed.dedup();
    Ok(albums_changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_separates_artists_in_tags() {
        let c = credits_from_tags(Some("Charli xcx, with lorde"), &[], &[]);
        assert_eq!(c.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["Charli xcx", "lorde"]);
        assert_eq!(credit_string(&c), "Charli xcx, with lorde");
        assert_eq!(split_with("A, With B, with C"), vec!["A", "B", "C"]);
        assert_eq!(split_with("Dancing With Wolves"), vec!["Dancing With Wolves"]);
    }

    #[tokio::test]
    async fn joined_artists_are_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let names = s
            .db
            .write(|c| {
                let now = time::now_ms();
                let artist_aka = |name: &str, mbid: Option<&str>, aliases: &str| -> Result<String> {
                    let id = ids::new_id();
                    c.execute(
                        "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, mbid, aliases, created_at, updated_at) VALUES (?1, ?2, ?3, ?2, ?3, ?4, ?5, ?6, ?6)",
                        params![id, name, text::match_key(name), mbid, aliases, now],
                    )?;
                    Ok(id)
                };
                let artist = |name: &str, mbid: Option<&str>| artist_aka(name, mbid, "[]");
                // Enriched as Charli: her MusicBrainz aliases.
                let joined = artist_aka("Charli xcx, with lorde", Some("260b6184-8828-48eb-945c-bc4cb6fc34ca"), r#"["Charli xcx","Charlotte Aitchison"]"#)?;
                // Enriched as Porter Robinson; a real group stays as it is.
                let porter = artist_aka("Ninajirachi & Porter Robinson", Some("4ae36ade-1798-48c4-b06b-cc68b7d3d83f"), r#"["Porter Robinson"]"#)?;
                let ninaj = artist("Ninajirachi", Some("6897b46a-9236-4480-9ed7-300f6b85d62f"))?;
                let elp = artist_aka("Emerson, Lake & Palmer", Some("ad996aef-0000-0000-0000-000000000000"), r#"["ELP","Emerson Lake & Palmer"]"#)?;
                let chase = artist_aka("Chase & Status", Some("82e454e2-0000-0000-0000-000000000000"), r#"["Chase and Status"]"#)?;
                let killbill = artist_aka("Kill Bill x Rav", Some("7ff25558-3e85-4ffd-9da9-88c9e4af6a2d"), r#"["Kill Bill: The Rapper"]"#)?;
                let rav = artist("Rav", Some("dd2ae026-4144-4ee3-a7b4-09434a465c34"))?;
                // No id, every part known: split.
                let daine = artist("daine", None)?;
                let both = artist("Ninajirachi & daine", None)?;
                let plain = artist("Charli xcx", None)?;
                let lorde = artist("Lorde", Some("8e494408-8620-4c6a-82c2-c2ca4a1e4f12"))?;
                let album = ids::new_id();
                c.execute(
                    "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, mb_release_id, added_at, created_at, updated_at)
                     VALUES (?1, 'BRAT', 'brat', 'brat', 'Charli xcx, with lorde', 'rel', ?2, ?2, ?2)",
                    params![album, now],
                )?;
                c.execute("INSERT INTO album_artists (album_id, artist_id) VALUES (?1, ?2)", params![album, joined])?;
                let track = |title: &str, rec: Option<&str>, artists: &[(&str, &str)]| -> Result<String> {
                    let id = ids::new_id();
                    c.execute(
                        "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, mb_recording_id, added_at, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?3, ?3, 'x', ?1, ?4, ?5, ?5, ?5)",
                        params![id, album, title, rec, now],
                    )?;
                    for (pos, (a, role)) in artists.iter().enumerate() {
                        c.execute("INSERT INTO track_artists (track_id, artist_id, position, role) VALUES (?1, ?2, ?3, ?4)", params![id, a, pos as i64, role])?;
                    }
                    Ok(id)
                };
                let t360 = track("360", Some("rec360"), &[(&joined, "main")])?;
                let girl = track("The girl, so confusing", None, &[(&joined, "main"), (&lorde, "featured")])?;
                let tagged = track("Tag only", None, &[(&joined, "main")])?;
                let plain_track = track("Old", None, &[(&plain, "main")])?;
                let wannacry = track("WannaCry", Some("recW"), &[(&ninaj, "main"), (&porter, "main")])?;
                let elp_track = track("Tarkus", Some("recT"), &[(&elp, "main")])?;
                let chase_track = track("Blind Faith", Some("recC"), &[(&chase, "main")])?;
                let kb_track = track("THINGS WILL GET MUCH WORSE", Some("recK"), &[(&killbill, "main"), (&rav, "main")])?;
                let its_you = track("It's You", None, &[(&both, "main")])?;
                let _ = (track("d", None, &[(&daine, "main")])?, artist("Ninajirachi solo", None)?);
                repair_with_joined_artists(c)?;
                let show = |t: &str| -> Result<String> { Ok(c.query_row("SELECT artist_credit FROM tracks WHERE id = ?1", [t], |r| r.get(0))?) };
                let more = (show(&wannacry)?, show(&elp_track)?, show(&its_you)?);
                let groups: Vec<String> = {
                    let mut st = c.prepare("SELECT name FROM artists WHERE id IN (?1, ?2, ?3) ORDER BY name")?;
                    st.query_map(params![elp, chase, killbill], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
                };
                let _ = (chase_track, show(&kb_track)?);
                let charlis: Vec<(String, Option<String>)> = {
                    let mut st = c.prepare("SELECT name, mbid FROM artists WHERE name_fold LIKE 'charli%'")?;
                    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?
                };
                let album_credit: String = c.query_row("SELECT artist_credit FROM albums WHERE id = ?1", [&album], |r| r.get(0))?;
                let joined_left: i64 = c.query_row("SELECT COUNT(*) FROM artists WHERE name IN ('Ninajirachi & Porter Robinson', 'Ninajirachi & daine')", [], |r| r.get(0))?;
                Ok((charlis, show(&t360)?, show(&girl)?, show(&tagged)?, show(&plain_track)?, album_credit, more, joined_left, groups))
            })
            .await
            .unwrap();
        assert_eq!(names.0, vec![("Charli xcx".to_string(), Some("260b6184-8828-48eb-945c-bc4cb6fc34ca".to_string()))], "one Charli, id kept");
        assert_eq!(names.1, "Charli xcx", "identified track: Charli alone");
        assert_eq!(names.2, "Charli xcx feat. Lorde", "Lorde already credited");
        assert_eq!(names.3, "Charli xcx, with lorde", "from tags: both, reading the same");
        assert_eq!(names.4, "Charli xcx", "the merged duplicate's tracks");
        assert_eq!(names.5, "Charli xcx", "identified album: Charli alone");
        assert_eq!(names.6.0, "Ninajirachi & Porter Robinson", "no longer \"Ninajirachi & Ninajirachi & Porter Robinson\"");
        assert_eq!(names.6.1, "x", "real group untouched (its credit is not even rewritten)");
        assert_eq!(names.6.2, "Ninajirachi & daine", "split into the two artists, reading the same");
        assert_eq!(names.7, 0, "no joined artists left");
        assert_eq!(names.8, vec!["Chase & Status", "Emerson, Lake & Palmer", "Kill Bill"], "real groups stay; Kill Bill by its companion Rav");
    }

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

    #[tokio::test]
    async fn joined_artists_are_split_in_place() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let now = time::now_ms();
            let album = ids::new_id();
            let track = ids::new_id();
            tx.execute(
                "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES (?1, 'Heroin', 'heroin', 'heroin', 'x', ?2, ?2, ?2)",
                params![album, now],
            )?;
            tx.execute(
                "INSERT INTO tracks (id, album_id, disc_number, track_number, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
                 VALUES (?1, ?2, 1, 1, 'Heroin', 'heroin', 'heroin', 'x', ?1, ?3, ?3, ?3)",
                params![track, album, now],
            )?;
            // As ingested before the fix, with a MusicBrainz id adopted from a match.
            let joined = Credit { name: "The Velvet Underground， Nico".into(), mbid: Some("37c61bf2-5fb1-47ae-9605-80025d956958".into()), ..Default::default() };
            set_album_credits(tx, &album, std::slice::from_ref(&joined))?;
            set_track_credits(tx, &track, &[joined])?;

            assert_eq!(repair_joined_artists(tx)?, vec![album.clone()]);
            let names = |table: &str, key: &str, owner: &str| -> Vec<String> {
                current_credits(tx, table, key, owner).unwrap().into_iter().map(|(_, c)| c.name).collect()
            };
            assert_eq!(names("album_artists", "album_id", &album), ["The Velvet Underground", "Nico"]);
            assert_eq!(names("track_artists", "track_id", &track), ["The Velvet Underground", "Nico"]);
            let credit: String = tx.query_row("SELECT artist_credit FROM tracks WHERE id = ?1", [&track], |r| r.get(0))?;
            assert_eq!(credit, "The Velvet Underground & Nico");
            let left: i64 = tx.query_row("SELECT COUNT(*) FROM artists WHERE instr(name, '，') > 0", [], |r| r.get(0))?;
            assert_eq!(left, 0);
            let (mbid, aliases): (Option<String>, String) =
                tx.query_row("SELECT mbid, aliases FROM artists WHERE name = 'The Velvet Underground'", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            assert_eq!(mbid, None, "Nico's id must not end up on The Velvet Underground");
            assert!(!aliases.contains('，'));
            assert!(repair_joined_artists(tx)?.is_empty(), "idempotent");
            Ok(())
        })
        .await
        .unwrap();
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
