//! Artist enrichment: MusicBrainz identity (strict MBID resolution), aliases and facts, bio
//! (Wikipedia / Last.fm), image (Wikidata / Deezer), genres and similar artists.

use std::collections::HashSet;

use jammie_core::{Error, Result, text, time};
use jammie_metadata::{LfmSimilar, MbArtist, MbArtistSummary, MbReleaseGroupSummary};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::enrich::{ArtistJob, is_various, link_from_url, soft, upsert_link};
use crate::jobs::JobCtx;
use crate::library::{self, genres};
use crate::state::AppState;

/// Minimum MusicBrainz search score (0–100) for an MBID candidate.
const MIN_SEARCH_SCORE: i32 = 85;
/// Image origins we may replace when re-enriching with `force`.
const AUTO_IMAGE_ORIGINS: &[&str] = &["wikidata", "deezer", "lastfm"];

#[derive(Debug, Clone)]
pub struct ArtistRow {
    pub name: String,
    pub mbid: Option<String>,
    pub image_hash: Option<String>,
    pub image_origin: Option<String>,
}

pub fn load_row(c: &Connection, id: &str) -> Result<Option<ArtistRow>> {
    Ok(c.query_row("SELECT name, mbid, image_hash, provenance FROM artists WHERE id = ?1", [id], |r| {
        let prov: String = r.get(3)?;
        let image_origin = serde_json::from_str::<std::collections::HashMap<String, String>>(&prov).ok().and_then(|m| m.get("image").cloned());
        Ok(ArtistRow { name: r.get(0)?, mbid: r.get(1)?, image_hash: r.get(2)?, image_origin })
    })
    .optional()?)
}

/// Titles the library has for this artist (album titles and track titles), as match keys.
pub fn library_titles(c: &Connection, artist_id: &str) -> Result<(Vec<String>, Vec<String>)> {
    let key = |t: String| text::match_key(&text::clean_title(&t));
    let mut st = c.prepare(
        "SELECT DISTINCT al.title FROM album_artists aa JOIN albums al ON al.id = aa.album_id WHERE aa.artist_id = ?1 AND aa.role = 'main'",
    )?;
    let albums: Vec<String> = st.query_map([artist_id], |r| r.get(0))?.collect::<std::result::Result<Vec<String>, _>>()?.into_iter().map(key).collect();
    let mut st = c.prepare(
        "SELECT DISTINCT t.title FROM track_artists ta JOIN tracks t ON t.id = ta.track_id WHERE ta.artist_id = ?1 LIMIT 300",
    )?;
    let tracks: Vec<String> = st.query_map([artist_id], |r| r.get(0))?.collect::<std::result::Result<Vec<String>, _>>()?.into_iter().map(key).collect();
    Ok((albums, tracks))
}

/// Candidates from a MusicBrainz artist search that are the same name (strictly).
pub fn strict_candidates(name: &str, results: &[MbArtistSummary]) -> Vec<MbArtistSummary> {
    let k = text::artist_key(name);
    results
        .iter()
        .filter(|a| a.score.unwrap_or(100) >= MIN_SEARCH_SCORE && text::artist_key(&a.name) == k)
        .cloned()
        .collect()
}

/// How much of the library's material appears in a candidate's discography. Album title hits
/// count double; singles show up as release groups, so track titles count too.
pub fn overlap(rgs: &[MbReleaseGroupSummary], albums: &[String], tracks: &[String]) -> usize {
    let rg_keys: HashSet<String> = rgs.iter().map(|g| text::match_key(&text::clean_title(&g.title))).collect();
    let hit = |k: &String| !k.is_empty() && (rg_keys.contains(k) || rg_keys.iter().any(|g| text::key_similarity(g, k) >= 0.92));
    albums.iter().filter(|k| hit(k)).count() * 2 + tracks.iter().filter(|k| hit(k)).count()
}

/// Pick the MBID among strict candidates. `discographies[i]` belongs to `cands[i]`.
/// - several namesakes: the one whose discography overlaps the library (unique best);
/// - a single candidate: accepted when it overlaps, or when the library has nothing to compare.
pub fn choose_mbid(cands: &[MbArtistSummary], discographies: &[Vec<MbReleaseGroupSummary>], albums: &[String], tracks: &[String]) -> Option<String> {
    if cands.is_empty() {
        return None;
    }
    let scores: Vec<usize> = discographies.iter().map(|d| overlap(d, albums, tracks)).collect();
    let best = scores.iter().copied().max().unwrap_or(0);
    if best > 0 {
        let winners: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] == best).collect();
        return (winners.len() == 1).then(|| cands[winners[0]].id.clone());
    }
    if cands.len() == 1 && albums.is_empty() && tracks.is_empty() {
        return Some(cands[0].id.clone());
    }
    None
}

/// Find the artist's MusicBrainz id by name, strictly (see [`choose_mbid`]). Never one that another
/// library artist already has.
pub async fn resolve_mbid(s: &AppState, artist_id: &str, name: &str) -> Result<Option<String>> {
    let chosen = lookup_mbid(s, artist_id, name).await?;
    // Never steal an MBID that another library artist already has.
    if let Some(m) = &chosen {
        if holder_of(s, m, artist_id).await?.is_some() {
            return Ok(None);
        }
    }
    Ok(chosen)
}

/// The library artist (other than `artist_id`) that has this MusicBrainz id.
async fn holder_of(s: &AppState, mbid: &str, artist_id: &str) -> Result<Option<String>> {
    let (m, id) = (mbid.to_string(), artist_id.to_string());
    s.db
        .read(move |c| Ok(c.query_row("SELECT id FROM artists WHERE mbid = ?1 AND id != ?2", params![m, id], |r| r.get(0)).optional()?))
        .await
}

/// [`resolve_mbid`] without the check that no other library artist has it.
async fn lookup_mbid(s: &AppState, artist_id: &str, name: &str) -> Result<Option<String>> {
    let integ = s.integrations.get(&s.settings);
    let mb = &integ.meta.mb;
    let results = mb.search_artists(name, 10).await?;
    let mut cands: Vec<MbArtistSummary> = strict_candidates(name, &results).into_iter().take(4).collect();
    // Known under another name on MusicBrainz ("Kanye West" is an alias of "Ye"): accepted only
    // when its discography overlaps the library (below).
    let by_alias = cands.is_empty();
    if by_alias {
        let k = text::artist_key(name);
        cands = results
            .iter()
            .filter(|a| a.score.unwrap_or(100) >= MIN_SEARCH_SCORE && a.aliases.iter().any(|x| text::artist_key(x) == k))
            .take(4)
            .cloned()
            .collect();
    }
    if cands.is_empty() {
        return Ok(None);
    }
    let id = artist_id.to_string();
    let (albums, tracks) = s.db.read(move |c| library_titles(c, &id)).await?;
    let mut discos = Vec::new();
    for c in &cands {
        discos.push(match mb.artist_release_groups(&c.id).await {
            Ok(d) => d,
            Err(Error::NotFound(_)) => vec![],
            Err(e) => return Err(e),
        });
    }
    if by_alias && (discos.iter().all(|d| overlap(d, &albums, &tracks) == 0)) {
        return Ok(None);
    }
    Ok(choose_mbid(&cands, &discos, &albums, &tracks))
}

fn aliases_of(c: &Connection, id: &str) -> Result<Vec<String>> {
    let raw: String = c.query_row("SELECT aliases FROM artists WHERE id = ?1", [id], |r| r.get(0))?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

/// Write MusicBrainz facts for an artist (inside a write transaction). Overridden fields are kept.
/// The name is only changed when it is the same name (case, accents or script, e.g.
/// "beyonce" → "Beyoncé", "Kino" → "Кино"); otherwise MusicBrainz's spelling becomes an alias.
/// Returns whether the artist was renamed.
pub fn apply_mb_artist(c: &Connection, id: &str, a: &MbArtist) -> Result<bool> {
    let ov = library::overridden(c, "artist", id)?;
    let (cur_name, cur_mbid): (String, Option<String>) =
        c.query_row("SELECT name, mbid FROM artists WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let mut fields: Vec<&str> = Vec::new();
    let mut renamed = false;
    let mut aliases = aliases_of(c, id)?;
    let mut name = cur_name.clone();

    if !ov.contains("name") && !a.name.trim().is_empty() && a.name != cur_name && text::match_key(&a.name) == text::match_key(&cur_name) {
        name = a.name.trim().to_string();
        c.execute("UPDATE artists SET name = ?1, name_fold = ?2 WHERE id = ?3", params![name, text::match_key(&name), id])?;
        aliases.push(cur_name.clone());
        renamed = true;
        fields.push("name");
    } else if a.name != cur_name {
        aliases.push(a.name.clone());
    }
    aliases.extend(a.aliases.iter().map(|al| al.name.clone()));
    // Dedupe, never list the current name, keep it bounded.
    let mut seen = HashSet::new();
    let aliases: Vec<String> = aliases
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != &name)
        .filter(|s| {
            let k = text::fold(s);
            k != text::fold(&name) && seen.insert(k)
        })
        .take(60)
        .collect();
    c.execute("UPDATE artists SET aliases = ?1 WHERE id = ?2", params![serde_json::to_string(&aliases)?, id])?;

    if !ov.contains("sort_name") && !a.sort_name.trim().is_empty() {
        // Only adopt the sort name when it belongs to the displayed name's script.
        let sort = a.sort_name.trim();
        if renamed || name == a.name || sort.is_ascii() == name.is_ascii() {
            c.execute("UPDATE artists SET sort_name = ?1, sort_key = ?2 WHERE id = ?3", params![sort, text::sort_key(sort), id])?;
            fields.push("sort_name");
        }
    }
    if !ov.contains("kind") {
        if let Some(k) = a.kind.as_deref().filter(|k| !k.is_empty()) {
            c.execute("UPDATE artists SET kind = ?1 WHERE id = ?2", params![k.to_ascii_lowercase(), id])?;
            fields.push("kind");
        }
    }
    if !ov.contains("country") {
        if let Some(v) = a.country.as_deref().filter(|v| !v.is_empty()) {
            c.execute("UPDATE artists SET country = ?1 WHERE id = ?2", params![v, id])?;
            fields.push("country");
        }
    }
    if !ov.contains("begin_date") {
        if let Some(v) = a.begin.as_deref().and_then(time::normalize_date) {
            c.execute("UPDATE artists SET begin_date = ?1 WHERE id = ?2", params![v, id])?;
            fields.push("begin_date");
        }
    }
    if !ov.contains("end_date") {
        if let Some(v) = a.end.as_deref().and_then(time::normalize_date) {
            c.execute("UPDATE artists SET end_date = ?1 WHERE id = ?2", params![v, id])?;
            fields.push("end_date");
        }
    }
    if !ov.contains("disambiguation") {
        if let Some(v) = a.disambiguation.as_deref().filter(|v| !v.trim().is_empty()) {
            c.execute("UPDATE artists SET disambiguation = ?1 WHERE id = ?2", params![v.trim(), id])?;
            fields.push("disambiguation");
        }
    }
    if !ov.contains("mbid") && cur_mbid.is_none() {
        let taken: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM artists WHERE mbid = ?1 AND id != ?2)", params![a.id, id], |r| r.get(0))?;
        if !taken {
            c.execute("UPDATE artists SET mbid = ?1 WHERE id = ?2", params![a.id, id])?;
            fields.push("mbid");
        }
    }
    upsert_link(c, "artist", id, "musicbrainz", &a.id, Some(&format!("https://musicbrainz.org/artist/{}", a.id)), 1.0)?;
    for u in &a.urls {
        link_from_url(c, "artist", id, &u.url, u.kind.eq_ignore_ascii_case("official homepage"))?;
    }
    c.execute(
        "UPDATE artists SET metadata_state = CASE WHEN metadata_state = 'manual' THEN 'manual' ELSE 'matched' END, updated_at = ?1 WHERE id = ?2",
        params![time::now_ms(), id],
    )?;
    library::set_provenance(c, "artists", id, &fields, "musicbrainz")?;
    if renamed {
        library::edit::refresh_credit_strings_for_artist(c, id)?;
    }
    Ok(renamed)
}

/// Replace the Last.fm similar-artist list (resolving library artists by MBID or name).
pub fn store_similar(c: &Connection, artist_id: &str, items: &[LfmSimilar]) -> Result<usize> {
    // Last.fm's `url` is the artist's page, not a picture.
    let items: Vec<LfmSimilar> = items.iter().map(|i| LfmSimilar { name: i.name.clone(), mbid: i.mbid.clone(), score: i.score, url: None }).collect();
    let n = store_similar_from(c, artist_id, "lastfm", &items)?;
    c.execute("UPDATE artists SET similar_refreshed_at = ?1 WHERE id = ?2", params![time::now_ms(), artist_id])?;
    Ok(n)
}

/// Replace one source's similar-artist list (resolving library artists by MBID or name).
pub fn store_similar_from(c: &Connection, artist_id: &str, source: &str, items: &[LfmSimilar]) -> Result<usize> {
    let now = time::now_ms();
    c.execute("DELETE FROM artist_similarity WHERE artist_id = ?1 AND source = ?2", params![artist_id, source])?;
    let mut n = 0;
    for it in items {
        let name = it.name.trim();
        if name.is_empty() {
            continue;
        }
        let mbid = it.mbid.clone().filter(|m| jammie_core::ids::looks_like_mbid(m));
        let mut other: Option<String> = match &mbid {
            Some(m) => c.query_row("SELECT id FROM artists WHERE mbid = ?1", [m], |r| r.get(0)).optional()?,
            None => None,
        };
        if other.is_none() {
            other = c
                .query_row(
                    "SELECT id FROM artists WHERE name_fold = ?1 ORDER BY (mbid IS NULL), created_at LIMIT 1",
                    [text::match_key(name)],
                    |r| r.get(0),
                )
                .optional()?;
        }
        if other.as_deref() == Some(artist_id) {
            continue;
        }
        c.execute(
            "INSERT OR REPLACE INTO artist_similarity (artist_id, source, other_name, other_artist_id, other_mbid, other_image_url, score, updated_at)
             VALUES (?1, ?7, ?2, ?3, ?4, ?8, ?5, ?6)",
            params![artist_id, name, other, mbid, it.score.clamp(0.0, 1.0) as f64, now, source, it.url],
        )?;
        n += 1;
    }
    Ok(n)
}

/// `similar.refresh` job: similar artists from Deezer and ListenBrainz (no keys), next to
/// Last.fm's. `url` carries the picture for Deezer's.
pub async fn job_similar(ctx: JobCtx) -> Result<Option<Value>> {
    #[derive(serde::Deserialize)]
    struct P {
        artist_id: String,
    }
    let p: P = ctx.payload()?;
    let s = &ctx.state;
    let id = p.artist_id.clone();
    let (name, mbid): (String, Option<String>) =
        s.db.read(move |c| Ok(c.query_row("SELECT name, mbid FROM artists WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?)).await?;
    let integ = s.integrations.get(&s.settings);
    let (dz, lb) = tokio::join!(integ.meta.deezer.related_artists(&name), async {
        match &mbid {
            Some(m) => integ.meta.listenbrainz.similar_artists(m).await.map(Some),
            None => Ok(None),
        }
    });
    let mut stored = (0, 0);
    if let Ok(list) = dz {
        let n = list.len().max(1) as f32;
        // Deezer gives an order, not scores: 1.0 for the most related down to 0.4.
        let items: Vec<LfmSimilar> = list
            .into_iter()
            .enumerate()
            .map(|(i, a)| LfmSimilar { name: a.name, mbid: None, score: 1.0 - 0.6 * i as f32 / n, url: a.picture_xl.or(a.picture_big) })
            .collect();
        let id = p.artist_id.clone();
        stored.0 = s.db.write(move |c| store_similar_from(c, &id, "deezer", &items)).await?;
    }
    if let Ok(Some(list)) = lb {
        let items: Vec<LfmSimilar> = list.into_iter().take(60).map(|(a, score)| LfmSimilar { name: a.name, mbid: Some(a.artist_mbid), score, url: None }).collect();
        let id = p.artist_id.clone();
        stored.1 = s.db.write(move |c| store_similar_from(c, &id, "listenbrainz", &items)).await?;
    }
    s.provider_cache.put(&format!("similar-multi:{}", p.artist_id), &true, Some(std::time::Duration::from_secs(30 * 24 * 3600))).await;
    Ok(Some(serde_json::json!({ "deezer": stored.0, "listenbrainz": stored.1 })))
}

/// `enrich.artist` job.
pub async fn job(ctx: JobCtx) -> Result<Option<Value>> {
    let p: ArtistJob = ctx.payload()?;
    let s = ctx.state.clone();
    let id = p.artist_id.clone();
    let Some(row) = s.db.read(move |c| load_row(c, &id)).await? else {
        return Ok(Some(json!({ "skipped": "artist no longer exists" })));
    };
    ctx.set_title(format!("Artist info for {}", row.name)).await;
    // A name joining several people ("Kanye West & Lil Pump", from download tags): split it up
    // first (the startup repair, now rather than at the next restart).
    if [" & ", " x ", ", with ", " / ", ", "].iter().any(|j| row.name.to_lowercase().contains(j)) {
        s.db.write(|tx| crate::library::credits::repair_with_joined_artists(tx)).await?;
        let id = p.artist_id.clone();
        let gone = s.db.read(move |c| Ok(!c.query_row("SELECT EXISTS(SELECT 1 FROM artists WHERE id = ?1)", [id], |r| r.get::<_, bool>(0))?)).await?;
        if gone {
            return Ok(Some(json!({ "skipped": "split into its artists" })));
        }
    }
    if is_various(&row.name) {
        let id = p.artist_id.clone();
        s.db.write(move |tx| Ok(tx.execute("UPDATE artists SET enriched_at = ?1 WHERE id = ?2", params![time::now_ms(), id])?)).await?;
        return Ok(Some(json!({ "skipped": "various artists" })));
    }
    let settings = s.settings.get();
    let integ = s.integrations.get(&s.settings);
    let mut notes: Vec<String> = Vec::new();

    // 1. Identity.
    ctx.progress(0.05, "Looking up MusicBrainz").await;
    let mut mbid = row.mbid.clone();
    if mbid.is_none() {
        mbid = lookup_mbid(&s, &p.artist_id, &row.name).await?;
        // Another library artist already is this MusicBrainz artist: the same artist under another
        // name ("Kanye West" and "Ye", a credit's spelling and the tags'). Merge into it, unless
        // either was edited by hand (the user may have separated them on purpose).
        if let Some(m) = mbid.clone()
            && let Some(other) = holder_of(&s, &m, &p.artist_id).await?
        {
            let (id, into) = (p.artist_id.clone(), other.clone());
            let merged = s
                .db
                .write(move |tx| {
                    let manual: bool = tx.query_row(
                        "SELECT COUNT(*) FROM artists WHERE id IN (?1, ?2) AND metadata_state = 'manual'",
                        params![id, into],
                        |r| r.get::<_, i64>(0),
                    )? > 0;
                    if manual {
                        return Ok(false);
                    }
                    crate::library::merge::merge_artists(tx, &into, std::slice::from_ref(&id))?;
                    Ok(true)
                })
                .await?;
            if merged {
                tracing::info!(artist = %row.name, into = %other, "merged a duplicate artist (same MusicBrainz artist)");
                // The merged artist picks up this name as an alias; refresh it as a whole.
                let _ = crate::enrich::enqueue_artist(&s, &other, true).await;
                return Ok(Some(json!({ "merged_into": other })));
            }
            mbid = None;
        }
    }
    ctx.check()?;
    let mut mb_artist: Option<MbArtist> = None;
    if let Some(m) = &mbid {
        match integ.meta.mb.artist(m).await {
            Ok(a) => mb_artist = Some(a),
            Err(Error::NotFound(_)) => {
                notes.push(format!("musicbrainz: artist {m} no longer exists"));
                mbid = None;
            }
            Err(e) => return Err(e),
        }
    }
    let mut name = row.name.clone();
    if let Some(a) = mb_artist.clone() {
        let id = p.artist_id.clone();
        s.db.write(move |tx| apply_mb_artist(tx, &id, &a)).await?;
        let id = p.artist_id.clone();
        name = s.db.read(move |c| Ok(c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| r.get::<_, String>(0))?)).await?;
    }
    let qid = mb_artist.as_ref().and_then(|a| a.wikidata_qid());

    // 2. Last.fm (bio fallback, tags, similar artists).
    ctx.progress(0.3, "Fetching artist info").await;
    let lfm_info = match &integ.meta.lastfm {
        Some(l) => soft(&mut notes, "lastfm", l.artist_info(&name, mbid.as_deref()).await),
        None => None,
    };

    // 3. Bio: Wikipedia lead section, else Last.fm.
    let mut bio: Option<(String, &'static str)> = None;
    if let Some(q) = &qid {
        if let Some(Some((textv, _url))) = soft(&mut notes, "wikipedia", integ.meta.wikidata.wikipedia_extract(q, "en").await) {
            bio = Some((textv, "wikipedia"));
        }
    }
    if bio.is_none() {
        if let Some(info) = &lfm_info {
            if let Some(b) = info.bio.clone().or(info.bio_summary.clone()).filter(|b| b.trim().len() > 40) {
                bio = Some((b, "lastfm"));
            }
        }
    }
    if let Some((b, src)) = bio {
        let id = p.artist_id.clone();
        s.db
            .write(move |tx| {
                if !library::overridden(tx, "artist", &id)?.contains("bio") {
                    tx.execute("UPDATE artists SET bio = ?1, bio_source = ?2, updated_at = ?3 WHERE id = ?4", params![b, src, time::now_ms(), id])?;
                    library::set_provenance(tx, "artists", &id, &["bio"], src)?;
                }
                Ok(())
            })
            .await?;
    }
    if let Some(info) = &lfm_info {
        if let Some(u) = info.url.clone() {
            let id = p.artist_id.clone();
            s.db.write(move |tx| upsert_link(tx, "artist", &id, "lastfm", &u, Some(&u), 0.8)).await?;
        }
    }

    // 4. Image.
    let may_replace = row.image_hash.is_none() || (p.force && row.image_origin.as_deref().is_some_and(|o| AUTO_IMAGE_ORIGINS.contains(&o)));
    if settings.library.fetch_artist_images && may_replace {
        ctx.progress(0.5, "Fetching artist image").await;
        let mut candidates: Vec<(String, &'static str)> = Vec::new();
        if let Some(q) = &qid {
            if let Some(Some(u)) = soft(&mut notes, "wikidata", integ.meta.wikidata.entity_image(q).await) {
                candidates.push((u, "wikidata"));
            }
        }
        if let Some(Some(u)) = soft(&mut notes, "deezer", integ.meta.deezer.artist_image(&name).await) {
            candidates.push((u, "deezer"));
        }
        for (url, origin) in candidates {
            match crate::artwork::store_url(&s, &url).await {
                Ok(art) => {
                    let id = p.artist_id.clone();
                    s.db.write(move |tx| crate::artwork::set_artist_image(tx, &id, &art, origin, false)).await?;
                    break;
                }
                Err(e) => notes.push(format!("image ({origin}): {e}")),
            }
        }
    }

    // 5. Genres.
    ctx.progress(0.7, "Collecting genres").await;
    let mb_items = mb_artist.as_ref().map(|a| {
        if !a.genres.is_empty() {
            let max = a.genres.iter().map(|t| t.count).max().unwrap_or(1).max(1) as f32;
            (a.genres.iter().map(|t| (t.name.clone(), (t.count.max(1) as f32 / max).clamp(0.2, 1.0), false)).collect::<Vec<_>>(), true)
        } else {
            let pairs: Vec<(String, u32)> = a.tags.iter().map(|t| (t.name.clone(), t.count)).collect();
            (genres::weighted_from_counts(&pairs, 8), false)
        }
    });
    let lfm_items = lfm_info.as_ref().filter(|i| !i.tags.is_empty()).map(|i| genres::weighted_from_counts(&i.tags, 8));
    let mut rym_items = None;
    if let Some(rym) = &integ.meta.rym {
        if let Some(Some(ra)) = soft(&mut notes, "rym", rym.find_artist(&name).await) {
            if text::artist_key(&ra.name) == text::artist_key(&name) {
                let n = ra.genres.len().max(1) as f32;
                rym_items = Some((
                    ra.genres.iter().enumerate().map(|(i, g)| (g.clone(), 1.0 - (i as f32 / n) * 0.4, i == 0)).collect::<Vec<_>>(),
                    ra.url.clone(),
                ));
            }
        }
    }

    // 6. Similar artists.
    ctx.progress(0.85, "Finding similar artists").await;
    let similar = match &integ.meta.lastfm {
        Some(l) => soft(&mut notes, "lastfm", l.similar_artists(&name, mbid.as_deref(), 40).await),
        None => None,
    };

    let id = p.artist_id.clone();
    let has_mbid = mbid.is_some();
    let similar_count = s
        .db
        .write(move |tx| {
            if !library::exists(tx, jammie_api::EntityType::Artist, &id)? {
                return Ok(0);
            }
            if let Some((items, curated)) = mb_items {
                genres::set_source(tx, "artist", &id, "musicbrainz", &items, curated)?;
            }
            if let Some(items) = lfm_items {
                genres::set_source(tx, "artist", &id, "lastfm", &items, false)?;
            }
            if let Some((items, url)) = rym_items {
                genres::set_source(tx, "artist", &id, "rym", &items, true)?;
                upsert_link(tx, "artist", &id, "rym", &url, Some(&url), 0.8)?;
            }
            let n = match similar {
                Some(list) => store_similar(tx, &id, &list)?,
                None => 0,
            };
            tx.execute(
                "UPDATE artists SET enriched_at = ?1,
                   metadata_state = CASE WHEN metadata_state IN ('manual', 'matched') THEN metadata_state
                                         WHEN ?2 THEN 'matched' ELSE 'unmatched' END
                 WHERE id = ?3",
                params![time::now_ms(), has_mbid, id],
            )?;
            Ok(n)
        })
        .await?;
    Ok(Some(json!({
        "mbid": mbid,
        "renamed_to": (name != row.name).then_some(name),
        "similar": similar_count,
        "notes": notes,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_core::ids;
    use jammie_metadata::{MbAlias, MbUrl};

    fn summary(id: &str, name: &str, score: i32) -> MbArtistSummary {
        MbArtistSummary { id: id.into(), name: name.into(), score: Some(score), ..Default::default() }
    }
    fn rg(title: &str) -> MbReleaseGroupSummary {
        MbReleaseGroupSummary { title: title.into(), ..Default::default() }
    }

    #[test]
    fn strict_mbid_resolution() {
        let results = vec![summary("a", "Nirvana", 100), summary("b", "Nirvana", 100), summary("c", "Nirvana UK", 90), summary("d", "Nirvana", 40)];
        let cands = strict_candidates("nirvana", &results);
        assert_eq!(cands.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
        let discos = vec![vec![rg("Nevermind"), rg("In Utero")], vec![rg("The Story of Simon Simopath")]];
        // Same keys as `library_titles` produces.
        let key = |t: &str| text::match_key(&text::clean_title(t));
        let albums = vec![key("Nevermind (Remastered)")];
        assert_eq!(choose_mbid(&cands, &discos, &albums, &[]).as_deref(), Some("a"));
        // No overlap with either namesake → don't guess.
        assert_eq!(choose_mbid(&cands, &discos, &[key("Something Else")], &[]), None);
        // A single candidate with no overlap while the library has titles → don't guess either.
        assert_eq!(choose_mbid(&cands[..1], &discos[..1], &[key("Something Else")], &[]), None);
        // ...but a single track matching a single is enough.
        assert_eq!(choose_mbid(&cands[..1], &[vec![rg("Lithium")]], &[], &[key("Lithium")]).as_deref(), Some("a"));
    }

    #[tokio::test]
    async fn applies_musicbrainz_artist() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let now = time::now_ms();
            let id = ids::new_id();
            tx.execute(
                "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, 'Kino', 'kino', 'Kino', 'kino', ?2, ?2)",
                params![id, now],
            )?;
            crate::enrich::record_override(tx, "artist", &id, "country", Value::from("DE"))?;
            tx.execute("UPDATE artists SET country = 'DE' WHERE id = ?1", [&id])?;
            let a = MbArtist {
                id: "11111111-1111-1111-1111-111111111111".into(),
                name: "Кино".into(),
                sort_name: "Kino".into(),
                kind: Some("Group".into()),
                country: Some("SU".into()),
                begin: Some("1981".into()),
                end: Some("1990-08-15".into()),
                aliases: vec![MbAlias { name: "Kino".into(), ..Default::default() }, MbAlias { name: "Kinoband".into(), ..Default::default() }],
                urls: vec![
                    MbUrl { kind: "wikidata".into(), url: "https://www.wikidata.org/wiki/Q193672".into() },
                    MbUrl { kind: "official homepage".into(), url: "https://kino.example.org/".into() },
                    MbUrl { kind: "social network".into(), url: "https://social.example.org/kino".into() },
                ],
                ..Default::default()
            };
            assert!(apply_mb_artist(tx, &id, &a)?);
            let (name, kind, country, end, mbid, aliases): (String, String, String, String, String, String) = tx.query_row(
                "SELECT name, kind, country, end_date, mbid, aliases FROM artists WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )?;
            assert_eq!(name, "Кино");
            assert_eq!(kind, "group");
            assert_eq!(country, "DE", "overridden field kept");
            assert_eq!(end, "1990-08-15");
            assert_eq!(mbid, a.id);
            let aliases: Vec<String> = serde_json::from_str(&aliases).unwrap();
            assert_eq!(aliases, vec!["Kino".to_string(), "Kinoband".to_string()]);
            let links: Vec<String> = {
                let mut st = tx.prepare("SELECT provider FROM external_links WHERE entity_id = ?1 ORDER BY provider")?;
                st.query_map([&id], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?
            };
            assert_eq!(links, vec!["homepage", "musicbrainz", "wikidata"]);

            // A different spelling is not a rename: it becomes an alias.
            let other = MbArtist { id: a.id.clone(), name: "Kino Band".into(), ..Default::default() };
            assert!(!apply_mb_artist(tx, &id, &other)?);
            let name: String = tx.query_row("SELECT name FROM artists WHERE id = ?1", [&id], |r| r.get(0))?;
            assert_eq!(name, "Кино");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn similar_artists_resolve_library_entities() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let now = time::now_ms();
            for (id, name, mbid) in [("a1", "Slowdive", None), ("a2", "Ride", Some("22222222-2222-2222-2222-222222222222")), ("a3", "Lush", None)] {
                tx.execute(
                    "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, mbid, created_at, updated_at) VALUES (?1, ?2, ?3, ?2, ?3, ?4, ?5, ?5)",
                    params![id, name, text::match_key(name), mbid, now],
                )?;
            }
            let items = vec![
                LfmSimilar { name: "RIDE".into(), mbid: Some("22222222-2222-2222-2222-222222222222".into()), score: 1.0, url: None },
                LfmSimilar { name: "lush".into(), mbid: None, score: 0.8, url: None },
                LfmSimilar { name: "Chapterhouse".into(), mbid: None, score: 0.5, url: None },
                LfmSimilar { name: "Slowdive".into(), mbid: None, score: 0.4, url: None },
            ];
            assert_eq!(store_similar(tx, "a1", &items)?, 3);
            let rows: Vec<(String, Option<String>)> = {
                let mut st = tx.prepare("SELECT other_name, other_artist_id FROM artist_similarity WHERE artist_id = 'a1' ORDER BY score DESC")?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?
            };
            assert_eq!(rows[0], ("RIDE".to_string(), Some("a2".to_string())));
            assert_eq!(rows[1], ("lush".to_string(), Some("a3".to_string())));
            assert_eq!(rows[2], ("Chapterhouse".to_string(), None));
            let refreshed: Option<i64> = tx.query_row("SELECT similar_refreshed_at FROM artists WHERE id = 'a1'", [], |r| r.get(0))?;
            assert!(refreshed.is_some());
            Ok(())
        })
        .await
        .unwrap();
    }
}
