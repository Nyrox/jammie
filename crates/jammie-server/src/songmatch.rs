//! Best-effort matching of online songs (queue entries, search results…):
//!
//! - what the song is: a bare upload ("Artist - Song (Official Video)" by "ArtistVEVO") gets the
//!   names, album and artwork a catalogue (YouTube Music's songs) has for it;
//! - whether the library has it, from whichever source it came: the same upload, the same ISRC,
//!   or the same artist and title, compared loosely (decorations like "(Official Video)" or
//!   "feat. X" don't count, versions like "Live" or "Remix" do);
//! - whether a source the settings rank higher has it too (to download from there instead).

use std::collections::HashSet;
use std::time::Duration;

use futures::{StreamExt, stream};
use jammie_api::{RemoteProvider, RemoteTrack, TrackMatch};
use jammie_core::{Error, Result, text};
use jammie_sources::Sources;
use jammie_sources::matcher::{CONFIDENT, TrackQuery, clean_artist, credit_names, resolve_track};
use rusqlite::{Connection, OptionalExtension, params};

use crate::api::remote::provider_str;
use crate::state::AppState;

/// How long what a catalogue said about a song is kept.
const META_TTL: Duration = Duration::from_secs(14 * 24 * 3600);
/// How long "a higher-ranked source has it (or not)" is kept: sources gain songs.
const PREFERRED_TTL: Duration = Duration::from_secs(24 * 3600);
/// Songs matched at once (each may search a provider or two).
const AT_ONCE: usize = 4;
/// The longest a provider lookup may take (unreachable providers retry for a while).
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(12);
/// Durations further apart than this aren't the same recording.
const MAX_DURATION_GAP_MS: i64 = 15_000;

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let n = s.len().checked_sub(suffix.len())?;
    (s.is_char_boundary(n) && s[n..].eq_ignore_ascii_case(suffix)).then(|| &s[..n])
}

/// An uploader's name as the artist's: "Daft Punk - Topic", "DaftPunkVEVO", "Daft Punk Official".
pub fn clean_uploader(s: &str) -> String {
    let mut cur = clean_artist(s);
    loop {
        let before = cur.len();
        for suffix in ["vevo", " official", " - official", " (official)"] {
            if let Some(rest) = strip_suffix_ci(&cur, suffix)
                && !rest.trim().is_empty()
            {
                cur = rest.trim().to_string();
            }
        }
        if cur.len() == before {
            break;
        }
    }
    if cur.is_empty() { s.trim().to_string() } else { cur }
}

/// Whether the part after " - " describes a version of the song rather than naming it
/// ("Song - Live at Wembley", "Song - 2011 Remaster").
fn version_suffix(s: &str) -> bool {
    let folded = text::fold(s);
    let f = folded.trim_start_matches(|c: char| c.is_ascii_digit() || c.is_whitespace());
    f.starts_with("remaster") || text::version_markers(f).first().is_some_and(|m| f.starts_with(m.as_str()))
}

/// Ways to read who and what a song is, best guess first: an upload titled "Artist - Song" names
/// its artist in the title (often better than the uploader's name); otherwise as given.
pub fn identities(t: &RemoteTrack) -> Vec<(String, String)> {
    let uploader = clean_uploader(&t.artist);
    let mut out: Vec<(String, String)> = vec![];
    for sep in [" - ", " – ", " — ", " | "] {
        let Some((left, right)) = t.title.split_once(sep) else { continue };
        let (left, right) = (left.trim(), right.trim());
        if left.is_empty() || right.is_empty() || version_suffix(right) {
            break;
        }
        let same = text::same_artist(left, &uploader) || text::artist_similarity(left, &uploader) >= 0.85;
        // Catalogue songs (with an album) are titled as they are; only uploads put the artist there.
        if same || t.album.is_none() {
            out.push((left.to_string(), right.to_string()));
        }
        break;
    }
    out.push((uploader, t.title.trim().to_string()));
    let mut seen = HashSet::new();
    out.retain(|(a, t)| seen.insert((text::artist_key(a), text::match_key(&text::clean_title(t)))));
    out
}

/// A library track that is the song `t`, if any (by source, ISRC, then artist and title).
pub fn library_match(c: &Connection, t: &RemoteTrack) -> Result<Option<String>> {
    if let Some(id) = by_source(c, t)? {
        return Ok(Some(id));
    }
    if let Some(isrc) = t.isrc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let id: Option<String> = c
            .query_row("SELECT id FROM tracks WHERE isrc = ?1 LIMIT 1", [isrc.to_ascii_uppercase()], |r| r.get(0))
            .optional()?;
        if id.is_some() {
            return Ok(id);
        }
    }
    let mut extra: Vec<String> = t.artists.iter().map(|a| clean_uploader(a)).collect();
    extra.retain(|a| !a.is_empty());
    for (artist, title) in identities(t) {
        if let Some(id) = by_name(c, &artist, &extra, &title, t.duration_ms)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// The library track downloaded from (or streaming) exactly this upload.
fn by_source(c: &Connection, t: &RemoteTrack) -> Result<Option<String>> {
    // Bandcamp search ids are `t:<album id>:<track id>`; downloads store the track id.
    let short = match t.provider {
        RemoteProvider::Bandcamp => t.id.strip_prefix("t:").and_then(|rest| rest.rsplit(':').next()).unwrap_or(&t.id),
        _ => &t.id,
    };
    Ok(c.query_row(
        "SELECT track_id FROM sources WHERE provider = ?1 AND external_id IN (?2, ?3) LIMIT 1",
        params![provider_str(t.provider), t.id, short],
        |r| r.get(0),
    )
    .optional()?)
}

/// Every name in a credit ("A & B feat. C" → A, B, C, and the whole).
fn names_of(credit: &str) -> Vec<String> {
    credit_names(credit).into_iter().map(|n| clean_uploader(&n)).filter(|n| !n.is_empty()).collect()
}

fn same_name(a: &str, b: &str) -> bool {
    let (ka, kb) = (text::compact_artist_key(a), text::compact_artist_key(b));
    (!ka.is_empty() && ka == kb) || text::artist_similarity(a, b) >= 0.9
}

/// A library track titled `title` (loosely) by `artist` (or one of `extra_artists`), the
/// closest in length when there are several.
fn by_name(c: &Connection, artist: &str, extra_artists: &[String], title: &str, duration_ms: Option<i64>) -> Result<Option<String>> {
    let clean = text::clean_title(title);
    let key = text::match_key(&clean);
    if key.is_empty() {
        return Ok(None);
    }
    let mut wanted = names_of(artist);
    wanted.extend(extra_artists.iter().cloned());
    let markers: HashSet<String> = text::version_markers(title).into_iter().collect();
    // The same title, or that title followed by more words ("Song feat X", "Song Live"): the
    // stored key is the bare title's, without cleaning.
    let mut st = c.prepare_cached(
        "SELECT t.id, t.title, t.artist_credit, t.duration_ms,
                (SELECT group_concat(ar.name, char(31)) FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id WHERE ta.track_id = t.id)
         FROM tracks t
         WHERE t.title_fold = ?1 OR (t.title_fold > ?2 AND t.title_fold < ?3)
         LIMIT 100",
    )?;
    let rows = st.query_map(params![key, format!("{key} "), format!("{key}!")], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<String>>(4)?))
    })?;
    let mut best: Option<(i64, String)> = None;
    for row in rows {
        let (id, cand_title, credit, cand_ms, names) = row?;
        if text::title_similarity(&clean, &cand_title) < 0.92 {
            continue;
        }
        let cand_markers: HashSet<String> = text::version_markers(&cand_title).into_iter().collect();
        if cand_markers != markers {
            continue;
        }
        let mut cand_names = names_of(&credit);
        cand_names.extend(names.unwrap_or_default().split('\u{1f}').filter(|n| !n.is_empty()).map(str::to_string));
        if !wanted.iter().any(|w| cand_names.iter().any(|c| same_name(w, c))) {
            continue;
        }
        let gap = match (duration_ms, cand_ms) {
            (Some(a), Some(b)) => (a - b).abs(),
            _ => MAX_DURATION_GAP_MS / 3,
        };
        if gap > MAX_DURATION_GAP_MS {
            continue;
        }
        if best.as_ref().is_none_or(|(g, _)| gap < *g) {
            best = Some((gap, id));
        }
    }
    Ok(best.map(|(_, id)| id))
}

/// `t` with what the catalogue's copy `c` knows better: names, album, artwork. What plays (the
/// provider, id, url and length) stays `t`'s.
fn merge(t: &RemoteTrack, c: &RemoteTrack) -> RemoteTrack {
    RemoteTrack {
        title: c.title.clone(),
        artist: c.artist.clone(),
        artists: if c.artists.is_empty() { t.artists.clone() } else { c.artists.clone() },
        album: c.album.clone().or_else(|| t.album.clone()),
        // A catalogue album id only means something on its own provider.
        album_id: if c.provider == t.provider { c.album_id.clone().or_else(|| t.album_id.clone()) } else { t.album_id.clone() },
        artwork_url: c.artwork_url.clone().or_else(|| t.artwork_url.clone()),
        isrc: t.isrc.clone().or_else(|| c.isrc.clone()),
        track_number: c.track_number.or(t.track_number),
        disc_number: c.disc_number.or(t.disc_number),
        year: c.year.or(t.year),
        duration_ms: t.duration_ms.or(c.duration_ms),
        ..t.clone()
    }
}

/// The catalogue song an upload is, when one matches confidently.
async fn lookup_catalogue(sources: &Sources, t: &RemoteTrack) -> Result<Option<RemoteTrack>> {
    // YouTube Music's songs come with albums and proper credits; without it, the sources there are.
    let providers = if sources.enabled().contains(&RemoteProvider::Youtube) { vec![RemoteProvider::Youtube] } else { sources.priority() };
    if providers.is_empty() {
        return Ok(None);
    }
    let mut answered = false;
    let mut failure = None;
    for (artist, title) in identities(t).into_iter().take(2) {
        let q = TrackQuery { title, artist, album: None, duration_ms: t.duration_ms, isrc: t.isrc.clone() };
        match resolve_track(sources, &q, &providers, 3).await {
            Ok(found) => {
                answered = true;
                if let Some(hit) = found.into_iter().find(|r| r.score >= CONFIDENT && r.track.album.is_some()) {
                    return Ok(Some(hit.track));
                }
            }
            Err(Error::NotConfigured(_)) => return Ok(None),
            Err(e) => failure = Some(e),
        }
    }
    // A search that failed outright isn't "not found" (and isn't cached as such).
    match failure {
        Some(e) if !answered => Err(e),
        _ => Ok(None),
    }
}

/// `t` described as well as a catalogue can: songs that already have an album are catalogue
/// entries; uploads are looked up (and kept a while).
/// At least the uploader's decorations go: "- Topic", "VEVO".
fn tidy(t: &RemoteTrack) -> RemoteTrack {
    let mut out = t.clone();
    out.artist = clean_uploader(&t.artist);
    out.artists = t.artists.iter().map(|a| clean_uploader(a)).collect();
    out
}

async fn describe(s: &AppState, sources: &Sources, t: &RemoteTrack) -> RemoteTrack {
    let out = tidy(t);
    if t.album.is_some() {
        return out;
    }
    let key = format!("match:meta:v1:{}:{}", provider_str(t.provider), t.id);
    let lookup = || async {
        tokio::time::timeout(LOOKUP_TIMEOUT, lookup_catalogue(sources, t)).await.map_err(|_| Error::upstream("songs", "lookup timed out"))?
    };
    match s.provider_cache.get_or_fetch(&key, Some(META_TTL), lookup).await {
        Ok(Some(c)) => merge(&out, &c),
        Ok(None) => out,
        Err(e) => {
            tracing::debug!(error = %e, id = %t.id, "song lookup failed");
            out
        }
    }
}

/// The same song on a source ranked above `t`'s in the settings, if one has it.
async fn preferred_source(s: &AppState, sources: &Sources, t: &RemoteTrack) -> Option<RemoteTrack> {
    let priority = sources.priority();
    let higher: Vec<RemoteProvider> = match priority.iter().position(|p| *p == t.provider) {
        Some(i) => priority[..i].to_vec(),
        None => priority.clone(),
    };
    if higher.is_empty() {
        return None;
    }
    let ranked = higher.iter().map(|p| provider_str(*p)).collect::<Vec<_>>().join(",");
    let key = format!("match:preferred:v1:{ranked}:{}:{}", provider_str(t.provider), t.id);
    let q = TrackQuery::from_remote(t);
    let found = s
        .provider_cache
        .get_or_fetch(&key, Some(PREFERRED_TTL), || async {
            match tokio::time::timeout(LOOKUP_TIMEOUT, resolve_track(sources, &q, &higher, 3)).await.map_err(|_| Error::upstream("songs", "lookup timed out"))? {
                Ok(v) => Ok(v.into_iter().find(|r| r.score >= CONFIDENT && r.track.streamable && higher.contains(&r.track.provider)).map(|r| r.track)),
                Err(Error::NotConfigured(_)) => Ok(None),
                Err(e) => Err(e),
            }
        })
        .await;
    match found {
        Ok(v) => v,
        Err(e) => {
            tracing::debug!(error = %e, id = %t.id, "preferred source lookup failed");
            None
        }
    }
}

async fn match_one(s: &AppState, sources: &Sources, t: RemoteTrack, local: bool) -> TrackMatch {
    let described = if local { tidy(&t) } else { describe(s, sources, &t).await };
    let lookup = |tracks: Vec<RemoteTrack>| {
        s.db.read(move |c| {
            for t in &tracks {
                if let Some(id) = library_match(c, t)? {
                    return Ok(crate::library::summary::track_summaries(c, &[id])?.into_iter().next());
                }
            }
            Ok(None)
        })
    };
    let mut library = lookup(vec![t.clone(), described.clone()]).await.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "library match failed");
        None
    });
    let mut preferred = None;
    if library.is_none() && !local {
        preferred = preferred_source(s, sources, &described).await;
        // The library may have it from that source, under names that didn't match.
        if let Some(p) = &preferred {
            library = lookup(vec![p.clone()]).await.ok().flatten();
            if library.is_some() {
                preferred = None;
            }
        }
    }
    let mut track = described;
    track.library_track_id = library.as_ref().map(|l| l.id.clone());
    TrackMatch { track, library, preferred }
}

/// Match `tracks` (in order); never fails as a whole: what can't be found stays as it was.
/// `local`: only against the library, asking no provider.
pub async fn match_tracks(s: &AppState, tracks: Vec<RemoteTrack>, local: bool) -> Vec<TrackMatch> {
    let sources = s.integrations.get(&s.settings).sources.clone();
    let at_once = if local { 16 } else { AT_ONCE };
    stream::iter(tracks).map(|t| match_one(s, &sources, t, local)).buffered(at_once).collect().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use jammie_core::{ids, time};

    fn remote(provider: RemoteProvider, id: &str, url: &str, title: &str, artists: &[&str]) -> RemoteTrack {
        RemoteTrack {
            provider,
            id: id.into(),
            url: url.into(),
            title: title.into(),
            artist: artists.join(", "),
            artists: artists.iter().map(|a| a.to_string()).collect(),
            album: None,
            album_id: None,
            duration_ms: None,
            artwork_url: None,
            isrc: None,
            track_number: None,
            disc_number: None,
            year: None,
            streamable: true,
            library_track_id: None,
        }
    }

    fn yt(title: &str, artist: &str) -> RemoteTrack {
        let mut t = remote(RemoteProvider::Youtube, "vid00000001", "u", title, &[artist]);
        t.duration_ms = Some(248_000);
        t
    }

    #[test]
    fn uploader_names() {
        assert_eq!(clean_uploader("Daft Punk - Topic"), "Daft Punk");
        assert_eq!(clean_uploader("DaftPunkVEVO"), "DaftPunk");
        assert_eq!(clean_uploader("Slowdive Official"), "Slowdive");
        assert_eq!(clean_uploader("Vevo"), "Vevo");
        assert_eq!(clean_uploader("Beach House"), "Beach House");
    }

    #[test]
    fn identities_of_uploads() {
        // "Artist - Song" from the artist's own channel.
        assert_eq!(identities(&yt("Daft Punk - Get Lucky (Official Audio)", "DaftPunkVEVO"))[0], ("Daft Punk".into(), "Get Lucky (Official Audio)".into()));
        // From someone else's channel: the title's artist first, the uploader as a fallback.
        let ids = identities(&yt("Slowdive - Alison", "Majestic Casual"));
        assert_eq!(ids, vec![("Slowdive".into(), "Alison".into()), ("Majestic Casual".into(), "Slowdive - Alison".into())]);
        // A version after the dash isn't an artist.
        assert_eq!(identities(&yt("Alison - Live at Primavera", "Slowdive")), vec![("Slowdive".into(), "Alison - Live at Primavera".into())]);
        assert_eq!(identities(&yt("Alison - 2010 Remaster", "Slowdive")).len(), 1);
        // Catalogue songs keep their titles.
        let mut song = yt("Pt. 1 - Intro", "Some Band");
        song.album = Some("Record".into());
        assert_eq!(identities(&song), vec![("Some Band".into(), "Pt. 1 - Intro".into())]);
    }

    fn add_track(tx: &rusqlite::Transaction, title: &str, artist: &str, duration: Option<i64>, isrc: Option<&str>, source: Option<(&str, &str)>) -> String {
        let (al, t, ar, now) = (ids::new_id(), ids::new_id(), ids::new_id(), time::now_ms());
        tx.execute(
            "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES (?1, 'Album', 'album', 'album', ?2, ?3, ?3, ?3)",
            params![al, artist, now],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, duration_ms, isrc, song_group, added_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?1, ?8, ?8, ?8)",
            params![t, al, title, text::match_key(title), artist, duration, isrc, now],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, ?2, ?3, ?2, ?3, ?4, ?4)",
            params![ar, artist, text::match_key(artist), now],
        )
        .unwrap();
        tx.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![t, ar]).unwrap();
        let (provider, external) = source.unwrap_or(("folder", ""));
        tx.execute(
            "INSERT INTO sources (id, track_id, kind, provider, external_id, added_at) VALUES (?1, ?2, 'file', ?3, ?4, ?5)",
            params![ids::new_id(), t, provider, (!external.is_empty()).then_some(external), now],
        )
        .unwrap();
        t
    }

    #[tokio::test]
    async fn library_matches_from_any_source() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let (lucky, alison, live, sourced, coded) = s
            .db
            .write(|tx| {
                Ok((
                    add_track(tx, "Get Lucky (feat. Pharrell Williams)", "Daft Punk", Some(248_500), None, None),
                    add_track(tx, "Alison", "Slowdive", Some(230_000), None, Some(("bandcamp", "123"))),
                    add_track(tx, "Alison (Live)", "Slowdive", Some(260_000), None, None),
                    add_track(tx, "Whatever", "Someone", None, None, Some(("youtube", "vid00000002"))),
                    add_track(tx, "Coded", "Coders", None, Some("USABC1234567"), None),
                ))
            })
            .await
            .unwrap();
        let found = |t: RemoteTrack| s.db.read(move |c| library_match(c, &t));

        // An upload from the artist's VEVO channel; the library's copy came from a folder.
        assert_eq!(found(yt("Daft Punk - Get Lucky (Official Audio) ft. Pharrell Williams", "DaftPunkVEVO")).await.unwrap(), Some(lucky.clone()));
        // An upload by someone else, titled "Artist - Song"; the library's copy came from Bandcamp.
        let mut upload = yt("Slowdive - Alison [HD]", "Majestic Casual");
        upload.duration_ms = Some(231_000);
        assert_eq!(found(upload.clone()).await.unwrap(), Some(alison.clone()));
        // The live version is another recording.
        let mut live_upload = yt("Slowdive - Alison (Live)", "Some Channel");
        live_upload.duration_ms = Some(259_000);
        assert_eq!(found(live_upload).await.unwrap(), Some(live));
        // Too long to be the same recording.
        upload.duration_ms = Some(400_000);
        assert_eq!(found(upload).await.unwrap(), None);
        // Another artist's song of the same name.
        assert_eq!(found(yt("Alison", "Elvis Costello")).await.unwrap(), None);
        // By the very upload, whatever its title says.
        let mut same = yt("Totally different", "Nobody");
        same.id = "vid00000002".into();
        assert_eq!(found(same).await.unwrap(), Some(sourced));
        // By ISRC.
        let mut by_isrc = yt("Unrelated name", "Nobody");
        by_isrc.isrc = Some("usabc1234567".into());
        assert_eq!(found(by_isrc).await.unwrap(), Some(coded));
    }

    #[test]
    fn merge_keeps_what_plays() {
        let t = yt("Daft Punk - Get Lucky (Official Audio)", "DaftPunkVEVO");
        let mut c = remote(RemoteProvider::Youtube, "song0000001", "u2", "Get Lucky", &["Daft Punk", "Pharrell Williams"]);
        c.album = Some("Random Access Memories".into());
        c.album_id = Some("MPREb_x".into());
        c.artwork_url = Some("square.jpg".into());
        c.duration_ms = Some(369_000);
        let m = merge(&t, &c);
        assert_eq!((m.id.as_str(), m.url.as_str(), m.duration_ms), ("vid00000001", "u", Some(248_000)));
        assert_eq!((m.title.as_str(), m.album.as_deref(), m.album_id.as_deref()), ("Get Lucky", Some("Random Access Memories"), Some("MPREb_x")));
        assert_eq!(m.artists, vec!["Daft Punk", "Pharrell Williams"]);
        // Another provider's album id would point nowhere.
        c.provider = RemoteProvider::Bandcamp;
        assert_eq!(merge(&t, &c).album_id, None);
    }
}
