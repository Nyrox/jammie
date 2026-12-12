//! Album identification (MusicBrainz release matching), applying a match, cover art and genres.

use std::collections::{HashMap, HashSet};

use jammie_api::{DistancePart, MatchCandidate, MissingTrack, TrackMapping};
use jammie_core::{Error, Result, ids, text, time};
use jammie_metadata::matcher::{self, LocalAlbum, LocalTrack, ReleaseMatch};
use jammie_metadata::{MbCredit, MbRelease};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::enrich::{AlbumJob, is_various, link_from_url, link_of, soft, upsert_link};
use crate::jobs::JobCtx;
use crate::library::credits::{self, Credit};
use crate::library::summary::album_type_str;
use crate::library::{self, genres};
use crate::state::AppState;

/// Two candidates from different release groups closer than this are ambiguous → review.
const AMBIGUITY: f32 = 0.02;

/// The album as stored, plus what identification needs.
#[derive(Debug, Clone)]
pub struct AlbumRow {
    pub title: String,
    pub artist_credit: String,
    pub main_artist: String,
    pub year: Option<i32>,
    pub state: String,
    pub mb_release_id: Option<String>,
    pub mb_release_group_id: Option<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub cover_hash: Option<String>,
    pub cover_origin: Option<String>,
    /// Tracks not mapped to the identified release (added after identification), bonus
    /// tracks excluded.
    pub unmapped: i64,
}

pub fn load_row(c: &Connection, album_id: &str) -> Result<Option<AlbumRow>> {
    let row = c
        .query_row(
            "SELECT title, artist_credit, year, metadata_state, mb_release_id, mb_release_group_id, label, catalog_number, cover_hash, provenance,
                    (SELECT COUNT(*) FROM tracks t WHERE t.album_id = albums.id AND t.mb_track_id IS NULL AND t.is_bonus = 0)
             FROM albums WHERE id = ?1",
            [album_id],
            |r| {
                let prov: String = r.get(9)?;
                let cover_origin = serde_json::from_str::<HashMap<String, String>>(&prov).ok().and_then(|m| m.get("cover").cloned());
                Ok(AlbumRow {
                    title: r.get(0)?,
                    artist_credit: r.get(1)?,
                    main_artist: String::new(),
                    year: r.get(2)?,
                    state: r.get(3)?,
                    mb_release_id: r.get(4)?,
                    mb_release_group_id: r.get(5)?,
                    label: r.get(6)?,
                    catalog_number: r.get(7)?,
                    cover_hash: r.get(8)?,
                    cover_origin,
                    unmapped: r.get(10)?,
                })
            },
        )
        .optional()?;
    let Some(mut row) = row else { return Ok(None) };
    let cr = credits::load(c, "album_artists", "album_id", album_id)?;
    row.main_artist = if cr.is_empty() { row.artist_credit.clone() } else { credits::main_name(&cr).to_string() };
    Ok(Some(row))
}

/// Local view of an album for the matcher, plus fingerprints `(track_id, compressed, secs)`.
pub fn load_local(c: &Connection, album_id: &str, row: &AlbumRow) -> Result<(LocalAlbum, Vec<(String, String, u32)>, Vec<(String, String)>)> {
    let mut st = c.prepare(
        "SELECT id, title, artist_credit, duration_ms, disc_number, track_number, mb_recording_id FROM tracks
         WHERE album_id = ?1 ORDER BY disc_number, track_number IS NULL, track_number, sort_key",
    )?;
    let tracks: Vec<LocalTrack> = st
        .query_map([album_id], |r| {
            Ok(LocalTrack {
                key: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                duration_ms: r.get(3)?,
                disc: r.get(4)?,
                number: r.get(5)?,
                mb_recording_id: r.get(6)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    // Best fingerprinted source per track.
    let mut st = c.prepare(
        "SELECT s.track_id, s.fingerprint FROM sources s JOIN tracks t ON t.id = s.track_id
         WHERE t.album_id = ?1 AND s.fingerprint IS NOT NULL ORDER BY s.quality_score DESC",
    )?;
    let mut fps: Vec<(String, String, u32)> = Vec::new();
    let mut seen = HashSet::new();
    for row in st.query_map([album_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (tid, raw) = row?;
        if !seen.insert(tid.clone()) {
            continue;
        }
        if let Some(fp) = jammie_media::Fingerprint::from_storage(&raw) {
            if !fp.raw.is_empty() {
                fps.push((tid, fp.compressed(), fp.duration_secs));
            }
        }
    }
    let titles = tracks.iter().map(|t| (t.key.clone(), t.title.clone())).collect();
    let local = LocalAlbum {
        title: row.title.clone(),
        artist: row.artist_credit.clone(),
        year: row.year,
        track_count: Some(tracks.len() as i32),
        tracks,
        mb_release_id: row.mb_release_id.clone(),
        mb_release_group_id: row.mb_release_group_id.clone(),
        barcode: None,
        catalog_number: row.catalog_number.clone(),
        label: row.label.clone(),
    };
    Ok((local, fps, titles))
}

/// Run identification. Network failures of the primary search propagate (so the job retries
/// instead of marking the album unmatched while MusicBrainz is down).
pub async fn identify(s: &AppState, local: &LocalAlbum, fps: &[(String, String, u32)], limit: usize) -> Result<Vec<ReleaseMatch>> {
    let integ = s.integrations.get(&s.settings);
    let mb = &integ.meta.mb;
    if !local.title.trim().is_empty() {
        let artist = if is_various(&local.artist) { "" } else { local.artist.as_str() };
        let count = local.track_count.map(|c| c as usize).unwrap_or(local.tracks.len());
        // Same arguments as `matcher::identify` uses → served from cache there.
        mb.search_releases(artist, &local.title, Some(count), 15).await?;
    }
    let fps: Vec<(String, String, u32)> = if integ.meta.acoustid.is_some() { fps.to_vec() } else { vec![] };
    matcher::identify(mb, integ.meta.acoustid.as_ref(), local, &fps, limit).await
}

fn position_label(disc: i32, multi_disc: bool, number: &str, position: i32) -> String {
    let n = if number.is_empty() { position.to_string() } else { number.to_string() };
    if multi_disc { format!("{disc}-{n}") } else { n }
}

/// Convert a matcher result into the API candidate shown in the review UI.
pub fn to_candidate(m: &ReleaseMatch, local_titles: &[(String, String)]) -> MatchCandidate {
    let r = &m.release;
    let multi = r.media.len() > 1;
    let by_key: HashMap<&str, &matcher::TrackAssignment> = m.mapping.iter().map(|a| (a.local_key.as_str(), a)).collect();
    let mapping = local_titles
        .iter()
        .map(|(id, title)| match by_key.get(id.as_str()) {
            Some(a) => TrackMapping {
                track_id: id.clone(),
                track_title: title.clone(),
                matched_position: Some(position_label(a.disc, multi, &a.number, a.position)),
                matched_title: Some(a.title.clone()),
                distance: a.distance,
            },
            None => TrackMapping { track_id: id.clone(), track_title: title.clone(), matched_position: None, matched_title: None, distance: 1.0 },
        })
        .collect();
    let label = r.labels.first();
    MatchCandidate {
        provider: "musicbrainz".into(),
        release_id: r.id.clone(),
        release_group_id: Some(r.release_group.id.clone()).filter(|s| !s.is_empty()),
        title: r.title.clone(),
        artist: r.artist(),
        date: r.date.clone(),
        country: r.country.clone(),
        label: label.and_then(|l| l.name.clone()),
        catalog_number: label.and_then(|l| l.catalog_number.clone()),
        format: r.format_summary(),
        track_count: r.track_count() as i32,
        disambiguation: r.disambiguation.clone().filter(|d| !d.is_empty()),
        score: m.score,
        distance: m.distance.iter().map(|d| DistancePart { name: d.name.clone(), value: d.value, weight: d.weight }).collect(),
        mapping,
        cover_url: r.has_front_cover.then(|| format!("https://coverartarchive.org/release/{}/front-250", r.id)),
    }
}

/// Replace the stored review candidates of an album.
pub fn store_candidates(c: &Connection, album_id: &str, cands: &[MatchCandidate]) -> Result<()> {
    c.execute("DELETE FROM match_candidates WHERE entity_type = 'album' AND entity_id = ?1", [album_id])?;
    let now = time::now_ms();
    for cand in cands {
        c.execute(
            "INSERT OR REPLACE INTO match_candidates (entity_type, entity_id, provider, external_id, score, data, created_at)
             VALUES ('album', ?1, ?2, ?3, ?4, ?5, ?6)",
            params![album_id, cand.provider, cand.release_id, cand.score as f64, serde_json::to_string(cand)?, now],
        )?;
    }
    Ok(())
}

/// MusicBrainz credits → library credits. Everyone after a "feat."-style join phrase is featured.
pub fn credits_from_mb(mb: &[MbCredit]) -> Vec<Credit> {
    let mut out = Vec::new();
    let mut feat = false;
    for c in mb {
        let name = if c.artist_name.trim().is_empty() { c.name.trim() } else { c.artist_name.trim() };
        if name.is_empty() {
            continue;
        }
        out.push(Credit {
            name: name.to_string(),
            mbid: Some(c.artist_id.clone()).filter(|m| ids::looks_like_mbid(m)),
            sort_name: Some(c.sort_name.clone()).filter(|s| !s.trim().is_empty()),
            join_phrase: c.join_phrase.clone(),
            featured: feat,
        });
        let jp = c.join_phrase.to_lowercase();
        if jp.contains("feat") || jp.contains("ft.") || jp.trim() == "with" || jp.contains(" with ") {
            feat = true;
        }
    }
    out
}

/// Before writing MusicBrainz credits, hand the MBIDs to the owner's existing MBID-less artists
/// they correspond to, so `find_or_create_artist` reuses those entities instead of creating a
/// second artist under another spelling or script ("Ryuichi Sakamoto" vs "坂本龍一").
/// Exact/transliterated name matches are already handled by `find_or_create_artist`.
fn adopt_artists(c: &Connection, table: &str, key: &str, owner: &str, new: &[Credit]) -> Result<()> {
    let mut st = c.prepare(&format!(
        "SELECT ar.id, ar.name FROM {table} x JOIN artists ar ON ar.id = x.artist_id
         WHERE x.{key} = ?1 AND ar.mbid IS NULL ORDER BY x.position"
    ))?;
    let old: Vec<(String, String)> = st.query_map([owner], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    if old.is_empty() {
        return Ok(());
    }
    let old_main_count: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE {key} = ?1 AND role = 'main'"), [owner], |r| r.get(0))?;
    let new_main_count = new.iter().filter(|c| !c.featured).count();
    let mut used: HashSet<String> = HashSet::new();
    // "Ninajirachi & Porter Robinson" (one artist from download tags) names two of the new
    // credits: it stands for several people and must not become any one of them.
    let new_keys: Vec<String> = new.iter().map(|c| text::artist_key(&c.name)).filter(|k| !k.is_empty()).collect();
    for (id, name) in &old {
        let k = text::artist_key(name);
        if new_keys.iter().filter(|n| k.contains(n.as_str())).count() >= 2 {
            used.insert(id.clone());
        }
    }
    for cr in new {
        let Some(mbid) = cr.mbid.as_deref() else { continue };
        let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM artists WHERE mbid = ?1)", [mbid], |r| r.get(0))?;
        if taken {
            continue;
        }
        let free = || old.iter().filter(|(id, _)| !used.contains(id));
        let close = free().find(|(_, name)| text::artist_similarity(name, &cr.name) >= 0.85);
        // A single artist on both sides written in different scripts is the same artist.
        let cross_script = || {
            free().next().filter(|(_, name)| {
                old.len() == 1
                    && old_main_count == 1
                    && new_main_count == 1
                    && !cr.featured
                    && !is_various(name)
                    && name.is_ascii() != cr.name.is_ascii()
            })
        };
        if let Some((id, _)) = close.or_else(cross_script) {
            c.execute("UPDATE artists SET mbid = ?1 WHERE id = ?2 AND mbid IS NULL", params![mbid, id])?;
            used.insert(id.clone());
        }
    }
    Ok(())
}

/// Credit display strings follow the artist entities' names (same as after an artist rename).
fn sync_credit_string(c: &Connection, owner_table: &str, table: &str, key: &str, owner: &str) -> Result<()> {
    let cr = credits::load(c, table, key, owner)?;
    if !cr.is_empty() {
        c.execute(&format!("UPDATE {owner_table} SET artist_credit = ?1 WHERE id = ?2"), params![credits::credit_string(&cr), owner])?;
    }
    Ok(())
}

/// What an apply changed.
#[derive(Debug, Default, Clone)]
pub struct Applied {
    /// Credited album + track artists (for follow-up artist enrichment).
    pub artist_ids: Vec<String>,
    pub tracks_updated: usize,
    /// The library already had this release: the album was merged into that one (and is gone).
    pub merged_into: Option<String>,
}

impl Applied {
    /// The album the matched tracks live in now.
    pub fn album_id<'a>(&'a self, applied_to: &'a str) -> &'a str {
        self.merged_into.as_deref().unwrap_or(applied_to)
    }
}

/// Write a release match into the library (inside a write transaction). `state` is `matched`
/// for automatic matches and `manual` when the user chose the release. Fields listed in
/// `field_overrides` are left alone.
pub fn apply_release(c: &Connection, album_id: &str, m: &ReleaseMatch, state: &str) -> Result<Applied> {
    let r = &m.release;
    let ov = library::overridden(c, "album", album_id)?;
    let now = time::now_ms();
    let mut fields: Vec<&str> = Vec::new();
    let mut applied = Applied::default();

    if !ov.contains("title") && !r.title.trim().is_empty() {
        let t = r.title.trim();
        c.execute(
            "UPDATE albums SET title = ?1, title_fold = ?2, sort_key = ?3 WHERE id = ?4",
            params![t, text::match_key(t), text::sort_key(t), album_id],
        )?;
        fields.push("title");
    }
    let rg = &r.release_group;
    let atype = super::album_type_from_mb(rg.primary_type.as_deref(), &rg.secondary_types);
    if !ov.contains("album_type") {
        c.execute("UPDATE albums SET album_type = ?1 WHERE id = ?2", params![album_type_str(atype), album_id])?;
        fields.push("album_type");
    }
    if !ov.contains("secondary_types") {
        let sec: Vec<String> = rg.secondary_types.iter().map(|s| s.to_lowercase()).collect();
        c.execute("UPDATE albums SET secondary_types = ?1 WHERE id = ?2", params![serde_json::to_string(&sec)?, album_id])?;
        fields.push("secondary_types");
    }
    if !ov.contains("release_date") {
        let date = rg.first_release_date.as_deref().or(r.date.as_deref()).and_then(time::normalize_date);
        if let Some(d) = date {
            c.execute("UPDATE albums SET release_date = ?1, year = ?2 WHERE id = ?3", params![d, time::year_of(&d), album_id])?;
            fields.push("release_date");
        }
    }
    let label = r.labels.first();
    if !ov.contains("label") {
        if let Some(l) = label.and_then(|l| l.name.clone()).filter(|l| !l.is_empty() && l != "[no label]") {
            c.execute("UPDATE albums SET label = ?1 WHERE id = ?2", params![l, album_id])?;
            fields.push("label");
        }
    }
    if !ov.contains("catalog_number") {
        if let Some(n) = label.and_then(|l| l.catalog_number.clone()).filter(|n| !n.is_empty() && n != "[none]") {
            c.execute("UPDATE albums SET catalog_number = ?1 WHERE id = ?2", params![n, album_id])?;
            fields.push("catalog_number");
        }
    }
    if !ov.contains("country") {
        if let Some(cn) = r.country.clone().filter(|x| !x.is_empty()) {
            c.execute("UPDATE albums SET country = ?1 WHERE id = ?2", params![cn, album_id])?;
            fields.push("country");
        }
    }
    if !ov.contains("mb_release_group_id") && !rg.id.is_empty() {
        c.execute("UPDATE albums SET mb_release_group_id = ?1 WHERE id = ?2", params![rg.id, album_id])?;
        fields.push("mb_release_group_id");
    }
    c.execute("UPDATE albums SET mb_release_id = ?1 WHERE id = ?2", params![r.id, album_id])?;
    if !ov.contains("artists") {
        let cr = credits_from_mb(&r.artist_credit);
        if !cr.is_empty() {
            adopt_artists(c, "album_artists", "album_id", album_id, &cr)?;
            applied.artist_ids.extend(credits::set_album_credits(c, album_id, &cr)?);
            sync_credit_string(c, "albums", "album_artists", "album_id", album_id)?;
            fields.push("artists");
        }
    }

    // Tracks.
    let album_tracks: HashSet<String> = {
        let mut st = c.prepare("SELECT id FROM tracks WHERE album_id = ?1")?;
        st.query_map([album_id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
    };
    let multi_disc = r.media.len() > 1;
    for a in &m.mapping {
        if !album_tracks.contains(&a.local_key) {
            continue;
        }
        let tid = a.local_key.as_str();
        let tov = library::overridden(c, "track", tid)?;
        let medium = r.media.iter().find(|md| md.position == a.disc);
        let mbt = medium.and_then(|md| md.tracks.iter().find(|t| t.id == a.mb_track_id));
        let mut tf: Vec<&str> = Vec::new();
        let mut regroup = false;
        if !tov.contains("title") && !a.title.trim().is_empty() {
            let t = a.title.trim();
            let n = c.execute(
                "UPDATE tracks SET title = ?1, title_fold = ?2, sort_key = ?3 WHERE id = ?4 AND title != ?1",
                params![t, text::match_key(t), text::sort_key(t), tid],
            )?;
            regroup |= n > 0;
            tf.push("title");
        }
        if !tov.contains("disc_number") {
            c.execute("UPDATE tracks SET disc_number = ?1 WHERE id = ?2", params![a.disc.max(1), tid])?;
            tf.push("disc_number");
        }
        if !tov.contains("track_number") {
            c.execute("UPDATE tracks SET track_number = ?1 WHERE id = ?2", params![a.position, tid])?;
            tf.push("track_number");
        }
        if !tov.contains("disc_title") {
            let dt = medium.and_then(|md| md.title.clone()).filter(|t| multi_disc && !t.trim().is_empty());
            c.execute("UPDATE tracks SET disc_title = ?1 WHERE id = ?2", params![dt, tid])?;
        }
        if !tov.contains("mb_recording_id") && !a.recording_id.is_empty() {
            c.execute("UPDATE tracks SET mb_recording_id = ?1 WHERE id = ?2", params![a.recording_id, tid])?;
            tf.push("mb_recording_id");
        }
        if !a.mb_track_id.is_empty() {
            c.execute("UPDATE tracks SET mb_track_id = ?1 WHERE id = ?2", params![a.mb_track_id, tid])?;
        }
        if let Some(t) = mbt {
            if !tov.contains("isrc") {
                if let Some(isrc) = t.isrcs.first() {
                    c.execute("UPDATE tracks SET isrc = ?1 WHERE id = ?2", params![isrc.to_ascii_uppercase(), tid])?;
                    tf.push("isrc");
                }
            }
            if !tov.contains("artists") && !t.artist_credit.is_empty() {
                let cr = credits_from_mb(&t.artist_credit);
                if !cr.is_empty() {
                    adopt_artists(c, "track_artists", "track_id", tid, &cr)?;
                    applied.artist_ids.extend(credits::set_track_credits(c, tid, &cr)?);
                    sync_credit_string(c, "tracks", "track_artists", "track_id", tid)?;
                    regroup = true;
                    tf.push("artists");
                }
            }
        }
        c.execute(
            "UPDATE tracks SET is_bonus = 0, metadata_state = CASE WHEN metadata_state = 'manual' THEN 'manual' ELSE ?1 END, updated_at = ?2 WHERE id = ?3",
            params![state, now, tid],
        )?;
        library::set_provenance(c, "tracks", tid, &tf, "musicbrainz")?;
        if regroup {
            library::edit::regroup_track(c, tid)?;
        }
        applied.tracks_updated += 1;
    }
    for extra in &m.extra_local {
        if album_tracks.contains(extra) {
            c.execute("UPDATE tracks SET is_bonus = 1, updated_at = ?1 WHERE id = ?2", params![now, extra])?;
        }
    }

    // Editions, missing tracks, links.
    c.execute(
        "INSERT OR REPLACE INTO album_editions (album_id, mb_release_id, title, disambiguation, date, country, format, track_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            album_id,
            r.id,
            r.title,
            r.disambiguation.clone().filter(|d| !d.is_empty()),
            r.date,
            r.country,
            r.format_summary(),
            r.track_count() as i64
        ],
    )?;
    let missing: Vec<MissingTrack> = m
        .missing
        .iter()
        .map(|t| MissingTrack {
            disc_number: t.disc,
            track_number: t.position,
            title: t.title.clone(),
            duration_ms: t.length_ms,
            mb_recording_id: Some(t.recording_id.clone()).filter(|r| !r.is_empty()),
        })
        .collect();
    c.execute("UPDATE albums SET missing_tracks = ?1 WHERE id = ?2", params![serde_json::to_string(&missing)?, album_id])?;
    if !rg.id.is_empty() {
        upsert_link(
            c,
            "album",
            album_id,
            "musicbrainz",
            &rg.id,
            Some(&format!("https://musicbrainz.org/release-group/{}", rg.id)),
            m.score,
        )?;
    }
    for u in &r.urls {
        link_from_url(c, "album", album_id, &u.url, false)?;
    }
    c.execute("DELETE FROM match_candidates WHERE entity_type = 'album' AND entity_id = ?1", [album_id])?;
    c.execute(
        "UPDATE albums SET metadata_state = ?1, enriched_at = ?2, updated_at = ?2 WHERE id = ?3",
        params![state, now, album_id],
    )?;
    library::set_provenance(c, "albums", album_id, &fields, "musicbrainz")?;
    applied.artist_ids.sort();
    applied.artist_ids.dedup();
    for a in &applied.artist_ids {
        genres::derive_artist(c, a)?;
    }
    // Songs of one album downloaded one by one each start as their own "single": once matched to
    // a release the library already has, they join that album instead of duplicating it.
    let twin: Option<String> = c
        .query_row(
            "SELECT id FROM albums WHERE mb_release_id = ?1 AND id != ?2 ORDER BY added_at LIMIT 1",
            params![r.id, album_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(into) = twin {
        library::merge::merge_albums(c, &into, &[album_id.to_string()])?;
        drop_present_from_missing(c, &into)?;
        applied.merged_into = Some(into);
    }
    Ok(applied)
}

/// A track the album has, as far as filling its `missing_tracks` goes.
pub(crate) struct PresentTrack {
    id: String,
    disc: i32,
    number: Option<i32>,
    recording: Option<String>,
    title_key: String,
}

fn title_key(title: &str) -> String {
    text::match_key(&text::clean_title(title))
}

pub(crate) fn present_tracks(c: &Connection, album_id: &str) -> Result<Vec<PresentTrack>> {
    let mut st = c.prepare("SELECT id, disc_number, track_number, mb_recording_id, title FROM tracks WHERE album_id = ?1")?;
    let rows = st.query_map([album_id], |r| {
        Ok(PresentTrack { id: r.get(0)?, disc: r.get(1)?, number: r.get(2)?, recording: r.get(3)?, title_key: title_key(&r.get::<_, String>(4)?) })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// For each missing slot, the present track that fills it, if any: the same recording, the same
/// position, or (tracks that joined the album after identification, without a number) the same
/// title. Each present track fills at most one slot.
fn fillers<'a>(missing: &[MissingTrack], have: &'a [PresentTrack]) -> Vec<Option<&'a PresentTrack>> {
    let mut used: HashSet<&str> = HashSet::new();
    let mut out: Vec<Option<&PresentTrack>> = vec![None; missing.len()];
    let passes: [&dyn Fn(&MissingTrack, &PresentTrack) -> bool; 2] = [
        &|m, t| (m.mb_recording_id.is_some() && m.mb_recording_id == t.recording) || (t.disc == m.disc_number && t.number == Some(m.track_number)),
        &|m, t| t.number.is_none() && !t.title_key.is_empty() && t.title_key == title_key(&m.title),
    ];
    for pass in passes {
        for (i, m) in missing.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            if let Some(t) = have.iter().find(|t| !used.contains(t.id.as_str()) && pass(m, t)) {
                used.insert(&t.id);
                out[i] = Some(t);
            }
        }
    }
    out
}

/// The `missing_tracks` the album still lacks.
pub(crate) fn still_missing(missing: Vec<MissingTrack>, have: &[PresentTrack]) -> Vec<MissingTrack> {
    let f = fillers(&missing, have);
    missing.into_iter().zip(f).filter(|(_, t)| t.is_none()).map(|(m, _)| m).collect()
}

/// Remove tracks the album now has from its `missing_tracks`. A track that filled a slot by
/// title takes that slot's disc and track number. Returns whether anything changed.
pub(crate) fn drop_present_from_missing(c: &Connection, album_id: &str) -> Result<bool> {
    let raw: Option<String> = c.query_row("SELECT missing_tracks FROM albums WHERE id = ?1", [album_id], |r| r.get(0)).optional()?;
    let Some(raw) = raw else { return Ok(false) };
    let missing: Vec<MissingTrack> = serde_json::from_str(&raw).unwrap_or_default();
    if missing.is_empty() {
        return Ok(false);
    }
    let have = present_tracks(c, album_id)?;
    let f = fillers(&missing, &have);
    let now = time::now_ms();
    let mut still: Vec<&MissingTrack> = Vec::new();
    for (m, t) in missing.iter().zip(&f) {
        match t {
            None => still.push(m),
            Some(t) if t.number.is_none() => {
                c.execute(
                    "UPDATE tracks SET disc_number = ?2, track_number = ?3, updated_at = ?4 WHERE id = ?1 AND track_number IS NULL",
                    params![t.id, m.disc_number, m.track_number, now],
                )?;
            }
            Some(_) => {}
        }
    }
    if still.len() == missing.len() {
        return Ok(false);
    }
    c.execute("UPDATE albums SET missing_tracks = ?1, updated_at = ?3 WHERE id = ?2", params![serde_json::to_string(&still)?, album_id, now])?;
    Ok(true)
}

/// [`drop_present_from_missing`] for every album that lists missing tracks (tracks downloaded or
/// moved into an album after it was identified). Returns the number of albums changed.
pub(crate) fn drop_present_everywhere(c: &Connection) -> Result<usize> {
    let ids: Vec<String> = {
        let mut st = c.prepare("SELECT id FROM albums WHERE missing_tracks != '[]'")?;
        st.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
    };
    let mut changed = 0;
    for id in ids {
        changed += drop_present_from_missing(c, &id)? as usize;
    }
    Ok(changed)
}

/// Cover origins we consider better than nothing but worse than Cover Art Archive
/// (video thumbnails, low-res provider art).
fn replaceable_cover_origin(origin: Option<&str>) -> bool {
    matches!(origin, Some("youtube" | "soundcloud" | "spotify" | "deezer" | "thumbnail"))
}

/// Fetch the release's front cover from Cover Art Archive when the album has none (or only a
/// low-quality one). Never replaces a user-chosen cover.
pub async fn apply_cover(s: &AppState, album_id: &str, release: &MbRelease, notes: &mut Vec<String>) {
    let id = album_id.to_string();
    let row = s.db.read(move |c| load_row(c, &id)).await.ok().flatten();
    let Some(row) = row else { return };
    if row.cover_hash.is_some() && !replaceable_cover_origin(row.cover_origin.as_deref()) {
        return;
    }
    let integ = s.integrations.get(&s.settings);
    let mut url = None;
    if release.has_front_cover {
        if let Some(imgs) = soft(notes, "coverartarchive", integ.meta.caa.release_images(&release.id).await) {
            url = imgs.iter().find(|i| i.front).map(|i| i.large_url.clone().unwrap_or_else(|| i.url.clone()));
        }
    }
    if url.is_none() && !release.release_group.id.is_empty() {
        if let Some(Some(img)) = soft(notes, "coverartarchive", integ.meta.caa.release_group_front(&release.release_group.id).await) {
            url = Some(img.large_url.clone().unwrap_or(img.url.clone()));
        }
    }
    let Some(url) = url else { return };
    match crate::artwork::store_url(s, &url).await {
        Ok(art) => {
            let id = album_id.to_string();
            let _ = s.db.write(move |tx| crate::artwork::set_album_cover(tx, &id, &art, "coverartarchive", false)).await;
        }
        Err(e) => notes.push(format!("cover: {e}")),
    }
}

/// Gather genres from every configured source and merge them (best effort; failures noted).
pub async fn refresh_genres(s: &AppState, album_id: &str, release: Option<&MbRelease>, notes: &mut Vec<String>) -> Result<()> {
    let id = album_id.to_string();
    let (row, rym_link) = s
        .db
        .read(move |c| Ok((load_row(c, &id)?, link_of(c, "album", &id, "rym")?)))
        .await?;
    let Some(row) = row else { return Ok(()) };
    let integ = s.integrations.get(&s.settings);
    let artist = row.main_artist.clone();
    let title = text::clean_title(&row.title);

    // MusicBrainz (curated genres; fall back to crowd tags).
    let mut fetched_release = None;
    if release.is_none() {
        if let Some(rid) = row.mb_release_id.clone() {
            fetched_release = soft(notes, "musicbrainz", integ.meta.mb.release(&rid).await);
        }
    }
    let release = release.or(fetched_release.as_ref());
    let mb_items: Option<(Vec<(String, f32, bool)>, bool)> = release.map(|r| {
        let g = r.all_genres();
        if !g.is_empty() {
            let max = g.iter().map(|t| t.count).max().unwrap_or(1).max(1) as f32;
            let items = g.iter().map(|t| (t.name.clone(), (t.count.max(1) as f32 / max).clamp(0.2, 1.0), false)).collect();
            (items, true)
        } else {
            let tags = jammie_metadata::musicbrainz::merge_tags(&[r.tags.as_slice(), r.release_group.tags.as_slice()]);
            let pairs: Vec<(String, u32)> = tags.iter().map(|t| (t.name.clone(), t.count)).collect();
            (genres::weighted_from_counts(&pairs, 8), false)
        }
    });

    // RateYourMusic (opt-in). A pasted link wins over search.
    let mut rym_items = None;
    let mut rym_found_url = None;
    if let Some(rym) = &integ.meta.rym {
        let res = match &rym_link {
            Some((_, Some(url), _)) => rym.release_by_url(url).await.map(Some),
            Some((ext, None, _)) if ext.starts_with("http") => rym.release_by_url(ext).await.map(Some),
            _ => rym.find_album(&artist, &title, row.year).await,
        };
        if let Some(Some(rel)) = soft(notes, "rym", res) {
            let mut items: Vec<(String, f32, bool)> = rel.primary_genres.iter().map(|g| (g.clone(), 1.0, true)).collect();
            items.extend(rel.secondary_genres.iter().map(|g| (g.clone(), 0.6, false)));
            rym_found_url = Some(rel.url.clone());
            rym_items = Some(items);
        }
    }

    // Discogs.
    let mut discogs_items = None;
    let mut discogs_link = None;
    if let Some(d) = &integ.meta.discogs {
        if let Some(Some(rel)) = soft(notes, "discogs", d.find_release(&artist, &title, row.year).await) {
            let mut items: Vec<(String, f32, bool)> = rel.genres.iter().map(|g| (g.clone(), 0.6, false)).collect();
            items.extend(rel.styles.iter().map(|g| (g.clone(), 1.0, false)));
            discogs_link = Some((rel.id, rel.kind.clone(), rel.url.clone(), rel.score));
            discogs_items = Some(items);
        }
    }

    // Last.fm crowd tags.
    let mut lastfm_items = None;
    if let Some(l) = &integ.meta.lastfm {
        if let Some(tags) = soft(notes, "lastfm", l.album_top_tags(&artist, &row.title).await) {
            lastfm_items = Some(genres::weighted_from_counts(&tags, 8));
        }
    }

    let id = album_id.to_string();
    s.db
        .write(move |tx| {
            if !library::exists(tx, jammie_api::EntityType::Album, &id)? {
                return Ok(());
            }
            if let Some((items, curated)) = mb_items {
                genres::set_source(tx, "album", &id, "musicbrainz", &items, curated)?;
            }
            if let Some(items) = rym_items {
                genres::set_source(tx, "album", &id, "rym", &items, true)?;
            }
            if let Some(url) = rym_found_url {
                upsert_link(tx, "album", &id, "rym", &url, Some(&url), 0.8)?;
            }
            if let Some(items) = discogs_items {
                genres::set_source(tx, "album", &id, "discogs", &items, true)?;
            }
            if let Some((did, kind, url, score)) = discogs_link {
                let ext = format!("{kind}/{did}");
                upsert_link(tx, "album", &id, "discogs", &ext, Some(&url), score.clamp(0.0, 1.0))?;
            }
            if let Some(items) = lastfm_items {
                genres::set_source(tx, "album", &id, "lastfm", &items, false)?;
            }
            Ok(())
        })
        .await
}

/// Parse a MusicBrainz release id from a bare id or a URL.
pub fn parse_release_id(s: &str) -> Option<String> {
    let s = s.trim();
    if ids::looks_like_mbid(s) {
        return Some(s.to_ascii_lowercase());
    }
    let u = url::Url::parse(s).ok()?;
    let mut segs = u.path_segments()?;
    while let Some(seg) = segs.next() {
        if seg == "release" {
            return segs.next().filter(|id| ids::looks_like_mbid(id)).map(|id| id.to_ascii_lowercase());
        }
    }
    None
}

/// Fetch a specific release, score it against the album and apply it as the user's choice.
pub async fn apply_by_release_id(s: &AppState, album_id: &str, release_id: &str) -> Result<Applied> {
    let rid = parse_release_id(release_id).ok_or_else(|| Error::invalid("not a MusicBrainz release id"))?;
    let id = album_id.to_string();
    let local = s
        .db
        .read(move |c| {
            let row = load_row(c, &id)?.ok_or_else(|| Error::not_found("album"))?;
            Ok(load_local(c, &id, &row)?.0)
        })
        .await?;
    let integ = s.integrations.get(&s.settings);
    let release = integ.meta.mb.release(&rid).await?;
    let m = matcher::score_release(&local, &release);
    let id = album_id.to_string();
    let m2 = m.clone();
    let applied = s.db.write(move |tx| apply_release(tx, &id, &m2, "manual")).await?;
    let mut notes = Vec::new();
    let album_id = applied.album_id(album_id).to_string();
    apply_cover(s, &album_id, &m.release, &mut notes).await;
    let _ = super::enqueue_album(s, &album_id, false, true).await;
    for a in &applied.artist_ids {
        super::schedule_artist(s, a, false).await;
    }
    Ok(applied)
}

fn ambiguous(results: &[ReleaseMatch]) -> bool {
    match (results.first(), results.get(1)) {
        (Some(a), Some(b)) => {
            b.score >= a.score - AMBIGUITY && !a.release.release_group.id.is_empty() && a.release.release_group.id != b.release.release_group.id
        }
        _ => false,
    }
}

/// What the job decided.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Apply,
    Review,
    Unmatched,
}

/// Pure decision rule (tested): auto-apply only confident, unambiguous matches.
pub fn decide(results: &[ReleaseMatch], threshold: f32) -> Decision {
    match results.first() {
        None => Decision::Unmatched,
        Some(best) if best.score >= threshold && !ambiguous(results) => Decision::Apply,
        Some(_) => Decision::Review,
    }
}

/// `enrich.album` job.
pub async fn job(ctx: JobCtx) -> Result<Option<Value>> {
    let p: AlbumJob = ctx.payload()?;
    let s = ctx.state.clone();
    let id = p.album_id.clone();
    let Some(row) = s.db.read(move |c| load_row(c, &id)).await? else {
        return Ok(Some(json!({ "skipped": "album no longer exists" })));
    };
    ctx.set_title(format!("Identify “{}” by {}", row.title, row.artist_credit)).await;
    let settings = s.settings.get();
    let mut notes: Vec<String> = Vec::new();
    let mut release: Option<MbRelease> = None;
    let mut decision = None;
    // The album being enriched; changes when applying merges it into the same release.
    let mut target = p.album_id.clone();
    let mut best_score = None;

    let should_identify = !p.genres_only
        && match row.state.as_str() {
            "manual" => p.force,
            // Matched albums are only re-identified when tracks were added since.
            "matched" if row.mb_release_id.is_some() => p.force || row.unmapped > 0,
            _ => p.force || settings.library.auto_identify,
        };

    if should_identify {
        ctx.progress(0.1, "Searching MusicBrainz").await;
        let id = p.album_id.clone();
        let row2 = row.clone();
        let (local, fps, titles) = s.db.read(move |c| load_local(c, &id, &row2)).await?;
        if local.tracks.is_empty() {
            return Ok(Some(json!({ "skipped": "album has no tracks" })));
        }
        let results = identify(&s, &local, &fps, 5).await?;
        ctx.check()?;
        best_score = results.first().map(|m| m.score);
        let mut d = decide(&results, settings.library.auto_apply_threshold);
        let mut chosen = results.first().cloned();
        // An already matched album that got new tracks keeps its release when it's still a
        // candidate, and is left alone (not downgraded to review) when it isn't.
        let keep_match = row.state == "matched" && !p.force;
        if keep_match && d != Decision::Apply {
            chosen = results.iter().find(|m| Some(&m.release.id) == row.mb_release_id.as_ref()).cloned();
            d = if chosen.is_some() { Decision::Apply } else { Decision::Unmatched };
        }
        let id = p.album_id.clone();
        match d {
            Decision::Apply => {
                ctx.progress(0.5, "Applying match").await;
                let m = chosen.clone().expect("apply has a candidate");
                let started_manual = row.state == "manual";
                let applied = s
                    .db
                    .write(move |tx| {
                        // The user may have picked a release while we were searching: theirs wins.
                        let now_state: Option<String> =
                            tx.query_row("SELECT metadata_state FROM albums WHERE id = ?1", [&id], |r| r.get(0)).optional()?;
                        match now_state.as_deref() {
                            None => Ok(None),
                            Some("manual") if !started_manual => Ok(None),
                            Some(_) => apply_release(tx, &id, &m, "matched").map(Some),
                        }
                    })
                    .await?;
                if let Some(applied) = applied {
                    let rel = chosen.map(|m| m.release).unwrap_or_default();
                    if let Some(into) = &applied.merged_into {
                        notes.push(format!("merged into album {into}: the library already had this release"));
                        target = into.clone();
                    }
                    apply_cover(&s, &target, &rel, &mut notes).await;
                    release = Some(rel);
                    for a in &applied.artist_ids {
                        super::schedule_artist(&s, a, false).await;
                    }
                } else {
                    notes.push("skipped applying: the album was matched by hand meanwhile".into());
                }
            }
            Decision::Review => {
                let cands: Vec<MatchCandidate> = results.iter().map(|m| to_candidate(m, &titles)).collect();
                s.db
                    .write(move |tx| {
                        store_candidates(tx, &id, &cands)?;
                        tx.execute(
                            "UPDATE albums SET metadata_state = 'review', updated_at = ?1 WHERE id = ?2 AND metadata_state != 'manual'",
                            params![time::now_ms(), id],
                        )?;
                        Ok(())
                    })
                    .await?;
            }
            Decision::Unmatched => {
                s.db
                    .write(move |tx| {
                        tx.execute("DELETE FROM match_candidates WHERE entity_type = 'album' AND entity_id = ?1", [&id])?;
                        tx.execute(
                            "UPDATE albums SET metadata_state = 'unmatched', updated_at = ?1 WHERE id = ?2 AND metadata_state NOT IN ('manual', 'matched')",
                            params![time::now_ms(), id],
                        )?;
                        Ok(())
                    })
                    .await?;
            }
        }
        decision = Some(d);
    }

    ctx.progress(0.7, "Collecting genres").await;
    refresh_genres(&s, &target, release.as_ref(), &mut notes).await?;

    // Main artists get their own enrichment (bio, image, similar artists) when not done yet.
    let id = target.clone();
    let artists: Vec<String> = s
        .db
        .write(move |tx| {
            tx.execute("UPDATE albums SET enriched_at = ?1 WHERE id = ?2", params![time::now_ms(), id])?;
            let mut st = tx.prepare("SELECT artist_id FROM album_artists WHERE album_id = ?1 AND role = 'main'")?;
            Ok(st.query_map([&id], |r| r.get(0))?.collect::<std::result::Result<Vec<String>, _>>()?)
        })
        .await?;
    for a in artists {
        super::schedule_artist(&s, &a, false).await;
    }
    let state = s
        .db
        .read({
            let id = target.clone();
            move |c| Ok(c.query_row("SELECT metadata_state FROM albums WHERE id = ?1", [id], |r| r.get::<_, String>(0)).optional()?)
        })
        .await?;
    Ok(Some(json!({
        "state": state,
        "decision": decision.map(|d| format!("{d:?}").to_lowercase()),
        "best_score": best_score,
        "release_id": release.as_ref().map(|r| r.id.clone()),
        "notes": notes,
    })))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn joined_tag_artist_does_not_adopt_an_mbid() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let mbid = s
            .db
            .write(|c| {
                let now = time::now_ms();
                let (artist, album, track) = (ids::new_id(), ids::new_id(), ids::new_id());
                c.execute(
                    "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at)
                     VALUES (?1, 'Ninajirachi & Porter Robinson', 'ninajirachi & porter robinson', 'x', 'x', ?2, ?2)",
                    params![artist, now],
                )?;
                c.execute(
                    "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES (?1, 'WannaCry', 'wannacry', 'w', 'x', ?2, ?2, ?2)",
                    params![album, now],
                )?;
                c.execute(
                    "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at)
                     VALUES (?1, ?2, 'WannaCry', 'wannacry', 'w', 'x', ?1, ?3, ?3, ?3)",
                    params![track, album, now],
                )?;
                c.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![track, artist])?;
                let new = vec![
                    Credit { name: "Ninajirachi".into(), mbid: Some("6897b46a-9236-4480-9ed7-300f6b85d62f".into()), join_phrase: " & ".into(), ..Default::default() },
                    Credit { name: "Porter Robinson".into(), mbid: Some("4ae36ade-1798-48c4-b06b-cc68b7d3d83f".into()), ..Default::default() },
                ];
                adopt_artists(c, "track_artists", "track_id", &track, &new)?;
                Ok(c.query_row("SELECT mbid FROM artists WHERE id = ?1", [&artist], |r| r.get::<_, Option<String>>(0))?)
            })
            .await
            .unwrap();
        assert_eq!(mbid, None);
    }

    #[test]
    fn missing_tracks_filled_by_recording_position_or_title() {
        let m = |n: i32, title: &str, rec: Option<&str>| MissingTrack {
            disc_number: 1,
            track_number: n,
            title: title.into(),
            duration_ms: None,
            mb_recording_id: rec.map(str::to_string),
        };
        let t = |id: &str, num: Option<i32>, rec: Option<&str>, title: &str| PresentTrack {
            id: id.into(),
            disc: 1,
            number: num,
            recording: rec.map(str::to_string),
            title_key: title_key(title),
        };
        let missing = vec![m(2, "Club classics", None), m(4, "I might say something stupid", None), m(5, "Talk talk", Some("rec5")), m(7, "Everything is romantic", None)];
        // Downloaded one by one after identification: no number, YouTube-style titles.
        let have = vec![
            t("a", None, None, "Club classics (Official Video)"),
            t("b", None, Some("rec5"), "Talk Talk"),
            t("c", Some(7), None, "Everything is romantic"),
            t("d", None, None, "Not on this album"),
        ];
        let still = still_missing(missing, &have);
        assert_eq!(still.iter().map(|m| m.track_number).collect::<Vec<_>>(), vec![4]);
        // One track fills one slot only.
        let still = still_missing(vec![m(1, "Song", None), m(9, "Song", None)], &[t("x", None, None, "Song")]);
        assert_eq!(still.len(), 1);
    }

    use super::*;
    use jammie_metadata::{MbLabelInfo, MbMedium, MbReleaseGroupSummary, MbTag, MbTrack, MbUrl};

    fn credit(id: &str, name: &str, jp: &str) -> MbCredit {
        MbCredit {
            artist_id: id.into(),
            name: name.into(),
            join_phrase: jp.into(),
            artist_name: name.into(),
            sort_name: name.into(),
            disambiguation: None,
        }
    }

    const ART: &str = "11111111-1111-1111-1111-111111111111";
    const FEAT: &str = "22222222-2222-2222-2222-222222222222";

    fn release() -> MbRelease {
        let tracks = vec![
            MbTrack {
                id: "aaaaaaaa-0000-0000-0000-000000000001".into(),
                position: 1,
                number: "1".into(),
                title: "Группа крови".into(),
                length_ms: Some(285_000),
                recording_id: "bbbbbbbb-0000-0000-0000-000000000001".into(),
                recording_title: "Группа крови".into(),
                recording_disambiguation: None,
                artist_credit: vec![credit(ART, "Кино", "")],
                isrcs: vec!["RUA000000001".into()],
            },
            MbTrack {
                id: "aaaaaaaa-0000-0000-0000-000000000002".into(),
                position: 2,
                number: "2".into(),
                title: "Закрой за мной дверь, я ухожу".into(),
                length_ms: Some(255_000),
                recording_id: "bbbbbbbb-0000-0000-0000-000000000002".into(),
                recording_title: "Закрой за мной дверь, я ухожу".into(),
                recording_disambiguation: None,
                artist_credit: vec![credit(ART, "Кино", " feat. "), credit(FEAT, "Гость", "")],
                isrcs: vec![],
            },
            MbTrack {
                id: "aaaaaaaa-0000-0000-0000-000000000003".into(),
                position: 3,
                number: "3".into(),
                title: "Война".into(),
                length_ms: Some(260_000),
                recording_id: "bbbbbbbb-0000-0000-0000-000000000003".into(),
                recording_title: "Война".into(),
                recording_disambiguation: None,
                artist_credit: vec![credit(ART, "Кино", "")],
                isrcs: vec![],
            },
        ];
        MbRelease {
            id: "cccccccc-0000-0000-0000-000000000001".into(),
            title: "Группа крови".into(),
            date: Some("1988-01-05".into()),
            country: Some("SU".into()),
            status: Some("Official".into()),
            artist_credit: vec![credit(ART, "Кино", "")],
            release_group: MbReleaseGroupSummary {
                id: "dddddddd-0000-0000-0000-000000000001".into(),
                title: "Группа крови".into(),
                primary_type: Some("Album".into()),
                first_release_date: Some("1988".into()),
                genres: vec![MbTag { name: "post-punk".into(), count: 3 }],
                ..Default::default()
            },
            labels: vec![MbLabelInfo { label_id: None, name: Some("Мелодия".into()), catalog_number: Some("C60 27409 009".into()) }],
            media: vec![MbMedium { position: 1, format: Some("Vinyl".into()), title: None, track_count: 3, tracks }],
            genres: vec![MbTag { name: "new wave".into(), count: 2 }],
            urls: vec![MbUrl { kind: "discogs".into(), url: "https://www.discogs.com/master/12345".into() }],
            has_front_cover: true,
            ..Default::default()
        }
    }

    /// Insert an album with two Latin-tagged tracks (as a rip from tags would look).
    fn seed(c: &Connection) -> (String, Vec<String>) {
        let now = time::now_ms();
        let album = ids::new_id();
        c.execute(
            "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at)
             VALUES (?1, 'Gruppa krovi', 'gruppa krovi', 'gruppa krovi', 'Kino', ?2, ?2, ?2)",
            params![album, now],
        )
        .unwrap();
        credits::set_album_credits(c, &album, &[Credit::named("Kino")]).unwrap();
        let mut tids = Vec::new();
        for (n, title, dur) in [(1, "Gruppa krovi", 284_000), (2, "Zakroy za mnoy dver", 256_000)] {
            let t = ids::new_id();
            c.execute(
                "INSERT INTO tracks (id, album_id, disc_number, track_number, title, title_fold, sort_key, artist_credit, duration_ms, song_group, added_at, created_at, updated_at)
                 VALUES (?1, ?2, 1, ?3, ?4, ?5, ?5, 'Kino', ?6, ?1, ?7, ?7, ?7)",
                params![t, album, n, title, text::match_key(title), dur, now],
            )
            .unwrap();
            credits::set_track_credits(c, &t, &[Credit::named("Kino")]).unwrap();
            tids.push(t);
        }
        (album, tids)
    }

    fn local_of(c: &Connection, album: &str) -> LocalAlbum {
        let row = load_row(c, album).unwrap().unwrap();
        load_local(c, album, &row).unwrap().0
    }

    /// Recording id of the second track of `release()`.
    const TRACK_2: &str = "bbbbbbbb-0000-0000-0000-000000000002";

    #[tokio::test]
    async fn songs_of_one_release_end_up_in_one_album() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            // Two songs of the same album, downloaded one by one: each its own album at first.
            let (first, t1) = seed(tx);
            tx.execute("DELETE FROM tracks WHERE id = ?1", [&t1[1]])?;
            let (second, t2) = seed(tx);
            tx.execute("DELETE FROM tracks WHERE id = ?1", [&t2[0]])?;

            let m = matcher::score_release(&local_of(tx, &first), &release());
            let a = apply_release(tx, &first, &m, "matched")?;
            assert!(a.merged_into.is_none());
            let missing: String = tx.query_row("SELECT missing_tracks FROM albums WHERE id = ?1", [&first], |r| r.get(0))?;
            assert!(missing.contains(TRACK_2), "track 2 is missing so far: {missing}");

            let m = matcher::score_release(&local_of(tx, &second), &release());
            let b = apply_release(tx, &second, &m, "matched")?;
            assert_eq!(b.merged_into.as_deref(), Some(first.as_str()));
            assert_eq!(b.album_id(&second), first);
            let gone: i64 = tx.query_row("SELECT COUNT(*) FROM albums WHERE id = ?1", [&second], |r| r.get(0))?;
            assert_eq!(gone, 0);
            let tracks: i64 = tx.query_row("SELECT COUNT(*) FROM tracks WHERE album_id = ?1", [&first], |r| r.get(0))?;
            assert_eq!(tracks, 2);
            let missing: String = tx.query_row("SELECT missing_tracks FROM albums WHERE id = ?1", [&first], |r| r.get(0))?;
            assert!(!missing.contains(TRACK_2), "no longer missing: {missing}");
            assert!(missing.contains("bbbbbbbb-0000-0000-0000-000000000003"), "track 3 still is: {missing}");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn apply_writes_release_and_respects_overrides() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (album, tids) = seed(tx);
            // The user fixed the second track's title by hand: it must survive.
            super::super::record_override(tx, "track", &tids[1], "title", Value::from("My Title"))?;
            tx.execute("UPDATE tracks SET title = 'My Title' WHERE id = ?1", [&tids[1]])?;
            let local = local_of(tx, &album);
            let m = matcher::score_release(&local, &release());
            assert_eq!(m.mapping.len(), 2, "both local tracks pair with the release");
            let applied = apply_release(tx, &album, &m, "matched")?;
            assert_eq!(applied.tracks_updated, 2);

            let (title, credit, rg, year, label, state, missing): (String, String, String, i32, String, String, String) = tx.query_row(
                "SELECT title, artist_credit, mb_release_group_id, year, label, metadata_state, missing_tracks FROM albums WHERE id = ?1",
                [&album],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )?;
            assert_eq!(title, "Группа крови");
            // The existing artist entity is reused (transliteration match), so the credit keeps
            // its name until artist enrichment renames it.
            assert_eq!(credit, "Kino");
            assert_eq!(rg, "dddddddd-0000-0000-0000-000000000001");
            assert_eq!(year, 1988);
            assert_eq!(label, "Мелодия");
            assert_eq!(state, "matched");
            let missing: Vec<MissingTrack> = serde_json::from_str(&missing).unwrap();
            assert_eq!(missing.len(), 1);
            assert_eq!(missing[0].title, "Война");

            // The artist entity was reused (translit match) and got the MBID + Cyrillic credit.
            let (n, mbid): (i64, Option<String>) = tx.query_row(
                "SELECT COUNT(*), MAX(mbid) FROM artists WHERE id IN (SELECT artist_id FROM album_artists WHERE album_id = ?1)",
                [&album],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(n, 1);
            assert_eq!(mbid.as_deref(), Some(ART));

            let t0: (String, Option<String>, Option<String>) = tx.query_row(
                "SELECT title, isrc, mb_recording_id FROM tracks WHERE id = ?1",
                [&tids[0]],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(t0.0, "Группа крови");
            assert_eq!(t0.1.as_deref(), Some("RUA000000001"));
            assert!(t0.2.is_some());
            let t1: (String, String) =
                tx.query_row("SELECT title, artist_credit FROM tracks WHERE id = ?1", [&tids[1]], |r| Ok((r.get(0)?, r.get(1)?)))?;
            assert_eq!(t1.0, "My Title", "overridden title kept");
            assert_eq!(t1.1, "Kino feat. Гость", "featured credit from the release");

            let editions: i64 = tx.query_row("SELECT COUNT(*) FROM album_editions WHERE album_id = ?1", [&album], |r| r.get(0))?;
            assert_eq!(editions, 1);
            let links: i64 = tx.query_row(
                "SELECT COUNT(*) FROM external_links WHERE entity_type = 'album' AND entity_id = ?1 AND provider IN ('musicbrainz', 'discogs')",
                [&album],
                |r| r.get(0),
            )?;
            assert_eq!(links, 2);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn album_override_blocks_fields() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (album, _) = seed(tx);
            super::super::record_override(tx, "album", &album, "title", Value::from("Gruppa krovi"))?;
            super::super::record_override(tx, "album", &album, "artists", Value::Null)?;
            let local = local_of(tx, &album);
            let m = matcher::score_release(&local, &release());
            apply_release(tx, &album, &m, "manual")?;
            let (title, credit, state): (String, String, String) = tx.query_row(
                "SELECT title, artist_credit, metadata_state FROM albums WHERE id = ?1",
                [&album],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(title, "Gruppa krovi");
            assert_eq!(credit, "Kino");
            assert_eq!(state, "manual");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn cross_script_artist_is_adopted() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let (album, _) = seed(tx);
            let before: String = tx.query_row("SELECT artist_id FROM album_artists WHERE album_id = ?1", [&album], |r| r.get(0))?;
            // MusicBrainz writes the name in another script that doesn't transliterate to "Kino".
            let mut rel = release();
            rel.artist_credit = vec![credit(ART, "電影", "")];
            let local = local_of(tx, &album);
            let m = matcher::score_release(&local, &rel);
            apply_release(tx, &album, &m, "matched")?;
            let (after, mbid): (String, Option<String>) = tx.query_row(
                "SELECT aa.artist_id, ar.mbid FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id WHERE aa.album_id = ?1",
                [&album],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(before, after, "no duplicate artist created");
            assert_eq!(mbid.as_deref(), Some(ART));
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn decisions() {
        let mk = |score: f32, rg: &str| ReleaseMatch {
            release: MbRelease { release_group: MbReleaseGroupSummary { id: rg.into(), ..Default::default() }, ..Default::default() },
            score,
            ..Default::default()
        };
        assert_eq!(decide(&[], 0.8), Decision::Unmatched);
        assert_eq!(decide(&[mk(0.9, "a")], 0.8), Decision::Apply);
        assert_eq!(decide(&[mk(0.7, "a")], 0.8), Decision::Review);
        // Two editions of the same release group: not ambiguous.
        assert_eq!(decide(&[mk(0.9, "a"), mk(0.895, "a")], 0.8), Decision::Apply);
        // Different release groups neck and neck: ask the user.
        assert_eq!(decide(&[mk(0.9, "a"), mk(0.89, "b")], 0.8), Decision::Review);
    }

    #[test]
    fn credits_and_ids() {
        let cr = credits_from_mb(&[credit(ART, "A", " & "), credit(FEAT, "B", " feat. "), credit(ART, "C", "")]);
        assert!(!cr[0].featured && !cr[1].featured && cr[2].featured);
        assert_eq!(credits::credit_string(&cr), "A & B feat. C");
        assert_eq!(
            parse_release_id("https://musicbrainz.org/release/CCCCCCCC-0000-0000-0000-000000000001/discids").as_deref(),
            Some("cccccccc-0000-0000-0000-000000000001")
        );
        assert_eq!(parse_release_id("nope"), None);
    }

    #[test]
    fn candidate_mapping() {
        let local_titles = vec![("t1".to_string(), "One".to_string()), ("t2".to_string(), "Bonus".to_string())];
        let m = ReleaseMatch {
            release: release(),
            score: 0.9,
            mapping: vec![matcher::TrackAssignment {
                local_key: "t1".into(),
                disc: 1,
                position: 1,
                number: "A1".into(),
                title: "Группа крови".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let c = to_candidate(&m, &local_titles);
        assert_eq!(c.mapping[0].matched_position.as_deref(), Some("A1"));
        assert_eq!(c.mapping[1].matched_title, None);
        assert_eq!(c.label.as_deref(), Some("Мелодия"));
        assert!(c.cover_url.unwrap().contains("front-250"));
    }
}
