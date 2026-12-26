//! Cross-source matching: find "the same track/album" on another provider and explain why.
//!
//! Scores are weighted sums of interpretable parts (title, artist, duration, …) in 0..=1, and
//! every score comes with human-readable reasons so the UI can show *why* a match was chosen.

use std::collections::HashSet;

use futures::future::join_all;
use jammie_api::{RemoteAlbum, RemoteProvider, RemoteTrack, ResolvedAlbum, ResolvedTrack};
use jammie_core::text;
use jammie_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::{SearchKinds, Sources};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackQuery {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub isrc: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlbumQuery {
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    pub track_count: Option<i32>,
}

impl TrackQuery {
    pub fn from_remote(t: &RemoteTrack) -> Self {
        Self {
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            duration_ms: t.duration_ms,
            isrc: t.isrc.clone(),
        }
    }
}

impl AlbumQuery {
    pub fn from_remote(a: &RemoteAlbum) -> Self {
        Self {
            title: a.title.clone(),
            artist: a.artist.clone(),
            year: a.year,
            track_count: a.track_count.or_else(|| (!a.tracks.is_empty()).then_some(a.tracks.len() as i32)),
        }
    }
}

/// Minimum score for a candidate to be returned at all.
pub const MIN_SCORE: f32 = 0.45;
/// Score above which automatic actions (download a Spotify track from YouTube…) are safe.
pub const CONFIDENT: f32 = 0.72;

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

/// Strip the channel decoration YouTube adds to auto-generated artist channels.
pub fn clean_artist(s: &str) -> String {
    s.trim().trim_end_matches(" - Topic").trim().to_string()
}

/// Split a credit like "A & B, C feat. D" into individual names for comparison.
pub fn credit_names(s: &str) -> Vec<String> {
    let (main, feats) = text::split_featured(s);
    let mut out = vec![main.clone()];
    for part in main.split([',', '&', '/', '×']).flat_map(|p| p.split(" x ")).flat_map(|p| p.split(" and ")) {
        let p = part.trim();
        if !p.is_empty() && !out.iter().any(|o| o == p) {
            out.push(p.to_string());
        }
    }
    out.extend(feats);
    out
}

fn best_artist_similarity(query_artist: &str, cand_artists: &[String]) -> f64 {
    let q = credit_names(query_artist);
    let mut best = 0f64;
    for c in cand_artists {
        let c = clean_artist(c);
        best = best.max(text::artist_similarity(query_artist, &c));
        // Primary credited artist matching any candidate artist is a strong signal.
        if let Some(primary) = q.get(1).or(q.first()) {
            best = best.max(text::artist_similarity(primary, &c) * 0.95);
        }
        for qn in &q {
            for cn in credit_names(&c) {
                best = best.max(text::artist_similarity(qn, &cn) * 0.92);
            }
        }
    }
    best
}

/// Remove an "Artist - " prefix from video-style titles when it matches the query artist.
fn strip_artist_prefix(title: &str, artist: &str) -> String {
    for sep in [" - ", " – ", " — ", " | "] {
        if let Some((left, right)) = title.split_once(sep)
            && text::artist_similarity(left.trim(), artist) >= 0.85 && !right.trim().is_empty() {
                return right.trim().to_string();
            }
    }
    title.to_string()
}

/// Score a candidate track against the query.
pub fn score_track(q: &TrackQuery, c: &RemoteTrack) -> (f32, Vec<String>) {
    let mut reasons = vec![];
    if let (Some(a), Some(b)) = (&q.isrc, &c.isrc)
        && !a.is_empty() && a.eq_ignore_ascii_case(b) {
            return (0.99, vec!["ISRC matches".into()]);
        }
    let cand_title = strip_artist_prefix(&c.title, &q.artist);

    // Title.
    let title = text::title_similarity(&q.title, &cand_title);
    reasons.push(if title >= 0.99 {
        "title matches".to_string()
    } else if title >= 0.75 {
        format!("title similar ({})", pct(title))
    } else {
        format!("title differs ({})", pct(title))
    });

    // Artist: credited artists, or the artist named in the title of an upload.
    let mut cand_artists = c.artists.clone();
    cand_artists.push(c.artist.clone());
    let mut artist = best_artist_similarity(&q.artist, &cand_artists);
    if artist < 0.8 && text::fold(&c.title).contains(&text::fold(&clean_artist(&q.artist))) && q.artist.chars().count() >= 3 {
        artist = artist.max(0.85);
        reasons.push("artist named in title".into());
    }
    reasons.push(if artist >= 0.97 {
        "artist matches".to_string()
    } else if artist >= 0.75 {
        format!("artist similar ({})", pct(artist))
    } else {
        format!("artist differs ({})", pct(artist))
    });

    // Duration.
    let duration = match (q.duration_ms, c.duration_ms) {
        (Some(a), Some(b)) => {
            let diff = (a - b).abs() as f64 / 1000.0;
            reasons.push(if diff < 1.5 { "duration within 1s".to_string() } else { format!("duration off by {diff:.0}s") });
            if diff <= 2.0 {
                1.0
            } else if diff <= 5.0 {
                0.8
            } else if diff <= 10.0 {
                0.45
            } else if diff <= 30.0 {
                0.15
            } else {
                0.0
            }
        }
        _ => {
            reasons.push("duration unknown".into());
            0.6
        }
    };

    // Album (minor signal).
    let album = match (&q.album, &c.album) {
        (Some(a), Some(b)) => {
            let s = text::title_similarity(a, b);
            if s >= 0.9 {
                reasons.push("same album".into());
            }
            s
        }
        _ => 0.5,
    };

    // String similarity is generous for short unrelated titles (Jaro-Winkler ≈ 0.5), so
    // stretch the useful 0.55..0.9 band and treat anything below as no match.
    let title_eff = if title >= 0.9 { title } else { ((title - 0.55).max(0.0) / 0.35) * 0.9 };
    let mut score = 0.45 * title_eff + 0.30 * artist + 0.20 * duration + 0.05 * album;

    // Version mismatch (live vs studio, remix vs original…).
    let qm: HashSet<String> = text::version_markers(&q.title).into_iter().collect();
    let cm: HashSet<String> = text::version_markers(&cand_title).into_iter().collect();
    let diff: Vec<&String> = qm.symmetric_difference(&cm).collect();
    if !diff.is_empty() {
        let penalty = (0.2 * diff.len() as f64).min(0.4);
        score -= penalty;
        let names: Vec<&str> = diff.iter().map(|s| s.as_str()).collect();
        reasons.push(format!("version mismatch ({})", names.join(", ")));
    }
    // Hard floor on clearly wrong titles regardless of other signals.
    if title < 0.6 {
        score = score.min(0.4);
    }
    (score.clamp(0.0, 1.0) as f32, reasons)
}

/// Score a candidate album against the query.
pub fn score_album(q: &AlbumQuery, c: &RemoteAlbum) -> (f32, Vec<String>) {
    let mut reasons = vec![];
    let title = text::title_similarity(&q.title, &c.title);
    reasons.push(if title >= 0.99 {
        "title matches".to_string()
    } else if title >= 0.75 {
        format!("title similar ({})", pct(title))
    } else {
        format!("title differs ({})", pct(title))
    });
    let artist = best_artist_similarity(&q.artist, std::slice::from_ref(&c.artist));
    reasons.push(if artist >= 0.97 { "artist matches".to_string() } else { format!("artist {}", pct(artist)) });
    let year = match (q.year, c.year) {
        (Some(a), Some(b)) => {
            let d = (a - b).abs();
            reasons.push(if d == 0 { "same year".to_string() } else { format!("year differs by {d}") });
            match d {
                0 => 1.0,
                1 => 0.8,
                2..=3 => 0.4,
                _ => 0.1,
            }
        }
        _ => 0.5,
    };
    let cand_count = c.track_count.or_else(|| (!c.tracks.is_empty()).then_some(c.tracks.len() as i32));
    let tracks = match (q.track_count, cand_count) {
        (Some(a), Some(b)) => {
            let d = (a - b).abs();
            reasons.push(if d == 0 { format!("{b} tracks, as expected") } else { format!("{b} tracks (expected {a})") });
            match d {
                0 => 1.0,
                1..=2 => 0.6,
                3..=5 => 0.3,
                _ => 0.0,
            }
        }
        _ => 0.5,
    };
    let title_eff = if title >= 0.9 { title } else { ((title - 0.55).max(0.0) / 0.35) * 0.9 };
    let mut score = 0.5 * title_eff + 0.3 * artist + 0.1 * year + 0.1 * tracks;
    if title < 0.6 {
        score = score.min(0.4);
    }
    (score.clamp(0.0, 1.0) as f32, reasons)
}

/// A well-known song (discovery, radio): YouTube Music first, where nearly all of them are and
/// which answers with durations (no extra page per hit); the other providers only when it has
/// no match `accept` takes. Far fewer requests than searching every provider for every song.
pub async fn resolve_track_first(s: &Sources, q: &TrackQuery, accept: impl Fn(&ResolvedTrack) -> bool) -> Option<ResolvedTrack> {
    let order = streamable_providers(s, &[]);
    let yt = RemoteProvider::Youtube;
    if order.contains(&yt) {
        if let Ok(found) = resolve_track(s, q, &[yt], 3).await
            && let Some(hit) = found.into_iter().find(|r| accept(r))
        {
            return Some(hit);
        }
        let rest: Vec<RemoteProvider> = order.into_iter().filter(|p| *p != yt).collect();
        if rest.is_empty() {
            return None;
        }
        return resolve_track(s, q, &rest, 3).await.ok()?.into_iter().find(|r| accept(r));
    }
    resolve_track(s, q, &[], 3).await.ok()?.into_iter().find(|r| accept(r))
}

fn streamable_providers(s: &Sources, providers: &[RemoteProvider]) -> Vec<RemoteProvider> {
    let base: Vec<RemoteProvider> = if providers.is_empty() { s.priority() } else { providers.to_vec() };
    let enabled = s.enabled();
    let mut out = vec![];
    for p in base {
        if p != RemoteProvider::Spotify && enabled.contains(&p) && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Sort: higher score first, but prefer the higher-priority provider among near-equal scores.
fn rank_key(score: f32, provider: RemoteProvider, order: &[RemoteProvider]) -> (i64, usize, i64) {
    let bucket = (score * 20.0).floor() as i64; // 0.05 buckets
    let prio = order.iter().position(|p| *p == provider).unwrap_or(order.len());
    (-bucket, prio, -((score * 10_000.0) as i64))
}

/// Find `q` on the given providers (default: configured priority, never Spotify).
pub async fn resolve_track(s: &Sources, q: &TrackQuery, providers: &[RemoteProvider], limit: usize) -> Result<Vec<ResolvedTrack>> {
    let order = streamable_providers(s, providers);
    if order.is_empty() {
        return Err(Error::NotConfigured("no streamable provider is enabled".into()));
    }
    let query = format!("{} {}", clean_artist(&q.artist), text::clean_title(&q.title));
    let searches = order.iter().map(|p| {
        let query = query.clone();
        async move {
            let provider = s.provider(*p).ok_or_else(|| Error::NotConfigured(crate::provider_name(*p).into()))?;
            let res = provider.search(&query, SearchKinds::TRACKS, 10).await?;
            let mut scored: Vec<ResolvedTrack> = res
                .tracks
                .into_iter()
                .filter(|t| t.streamable)
                .map(|t| {
                    let (score, reasons) = score_track(q, &t);
                    ResolvedTrack { track: t, score, reasons }
                })
                .collect();
            // Fill in missing durations for promising candidates (e.g. Bandcamp search hits).
            if q.duration_ms.is_some() {
                scored.sort_by(|a, b| b.score.total_cmp(&a.score));
                for r in scored.iter_mut().take(3) {
                    if r.track.duration_ms.is_none() && r.score >= 0.6
                        && let Ok(full) = provider.track(&r.track.id).await {
                            let (score, reasons) = score_track(q, &full);
                            *r = ResolvedTrack { track: full, score, reasons };
                        }
                }
            }
            Ok::<_, Error>(scored)
        }
    });
    let results = join_all(searches).await;
    let mut all = vec![];
    let mut first_err = None;
    for r in results {
        match r {
            Ok(v) => all.extend(v),
            Err(e) => {
                tracing::debug!(error = %e, "resolve_track: provider search failed");
                first_err.get_or_insert(e);
            }
        }
    }
    if all.is_empty()
        && let Some(e) = first_err {
            return Err(e);
        }
    all.retain(|r| r.score >= MIN_SCORE);
    all.sort_by_key(|r| rank_key(r.score, r.track.provider, &order));
    all.truncate(limit.max(1));
    Ok(all)
}

/// Find album `q` on the given providers.
pub async fn resolve_album(s: &Sources, q: &AlbumQuery, providers: &[RemoteProvider], limit: usize) -> Result<Vec<ResolvedAlbum>> {
    let order = streamable_providers(s, providers);
    if order.is_empty() {
        return Err(Error::NotConfigured("no streamable provider is enabled".into()));
    }
    let query = format!("{} {}", clean_artist(&q.artist), q.title);
    let searches = order.iter().map(|p| {
        let query = query.clone();
        async move {
            let provider = s.provider(*p).ok_or_else(|| Error::NotConfigured(crate::provider_name(*p).into()))?;
            let res = provider.search(&query, SearchKinds::ALBUMS, 10).await?;
            let mut scored: Vec<ResolvedAlbum> = res
                .albums
                .into_iter()
                .map(|a| {
                    let (score, reasons) = score_album(q, &a);
                    ResolvedAlbum { album: a, score, reasons }
                })
                .collect();
            scored.sort_by(|a, b| b.score.total_cmp(&a.score));
            // Fetch full details (track count, year) for the top candidates.
            for r in scored.iter_mut().take(2) {
                let incomplete = r.album.tracks.is_empty() && (q.track_count.is_some() || q.year.is_some());
                if incomplete && r.score >= 0.55
                    && let Ok(full) = provider.album(&r.album.id).await {
                        let (score, reasons) = score_album(q, &full);
                        *r = ResolvedAlbum { album: full, score, reasons };
                    }
            }
            Ok::<_, Error>(scored)
        }
    });
    let mut all = vec![];
    let mut first_err = None;
    for r in join_all(searches).await {
        match r {
            Ok(v) => all.extend(v),
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    if all.is_empty()
        && let Some(e) = first_err {
            return Err(e);
        }
    all.retain(|r| r.score >= MIN_SCORE);
    all.sort_by_key(|r| rank_key(r.score, r.album.provider, &order));
    all.truncate(limit.max(1));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(p: RemoteProvider, title: &str, artist: &str, dur: Option<i64>) -> RemoteTrack {
        let mut t = crate::remote_track(p, "x".into(), "u".into(), title.into(), vec![artist.into()]);
        t.duration_ms = dur;
        t
    }

    fn q(title: &str, artist: &str, dur: Option<i64>) -> TrackQuery {
        TrackQuery { title: title.into(), artist: artist.into(), duration_ms: dur, ..Default::default() }
    }

    #[test]
    fn exact_match_scores_high() {
        let (s, r) = score_track(&q("When the Sun Hits", "Slowdive", Some(288_000)), &track(RemoteProvider::Youtube, "When the Sun Hits", "Slowdive", Some(288_500)));
        assert!(s > 0.95, "{s} {r:?}");
        assert!(r.contains(&"duration within 1s".to_string()));
    }

    #[test]
    fn video_titles_and_topic_channels() {
        let c = track(RemoteProvider::Youtube, "Slowdive - When the Sun Hits (Official Video)", "Slowdive - Topic", Some(290_000));
        let (s, _) = score_track(&q("When the Sun Hits", "Slowdive", Some(288_000)), &c);
        assert!(s > 0.9, "{s}");
        // Label upload: artist only in the title.
        let c = track(RemoteProvider::Youtube, "Slowdive - Alison", "Creation Records", Some(233_000));
        let (s, r) = score_track(&q("Alison", "Slowdive", Some(233_000)), &c);
        assert!(s > 0.85, "{s} {r:?}");
    }

    #[test]
    fn non_latin() {
        let c = track(RemoteProvider::Bandcamp, "Группа крови", "Кино", Some(285_000));
        let (s, _) = score_track(&q("Группа крови", "Кино", Some(285_000)), &c);
        assert!(s > 0.95);
        // Transliterated query still matches.
        let (s, _) = score_track(&q("Gruppa krovi", "Kino", Some(285_000)), &c);
        assert!(s > 0.8, "{s}");
    }

    #[test]
    fn penalties() {
        let (live, r) = score_track(&q("Alison", "Slowdive", Some(233_000)), &track(RemoteProvider::Youtube, "Alison (Live)", "Slowdive", Some(240_000)));
        assert!(live < 0.8, "{live}");
        assert!(r.iter().any(|x| x.contains("version mismatch")));
        let (wrong, _) = score_track(&q("Alison", "Slowdive", Some(233_000)), &track(RemoteProvider::Youtube, "Machine Gun", "Slowdive", Some(233_000)));
        assert!(wrong < MIN_SCORE);
        let (far, _) = score_track(&q("Alison", "Slowdive", Some(233_000)), &track(RemoteProvider::Youtube, "Alison", "Slowdive", Some(600_000)));
        assert!(far < 0.85);
        let mut a = track(RemoteProvider::Youtube, "Totally different", "Nobody", None);
        a.isrc = Some("GBAAA9300001".into());
        let mut query = q("Alison", "Slowdive", None);
        query.isrc = Some("gbaaa9300001".into());
        assert_eq!(score_track(&query, &a).0, 0.99);
    }

    #[test]
    fn featured_artists() {
        let mut c = track(RemoteProvider::Spotify, "Song", "A", Some(200_000));
        c.artists = vec!["A".into(), "B".into()];
        c.artist = "A, B".into();
        let (s, _) = score_track(&q("Song (feat. B)", "A", Some(200_000)), &c);
        assert!(s > 0.9, "{s}");
        let (s, _) = score_track(&q("Song", "A & B", Some(200_000)), &c);
        assert!(s > 0.9, "{s}");
    }

    #[test]
    fn albums() {
        let mut c = crate::remote_album(RemoteProvider::Bandcamp, "a".into(), "u".into(), "Souvlaki".into(), "Slowdive".into());
        c.year = Some(1993);
        c.track_count = Some(10);
        let query = AlbumQuery { title: "Souvlaki".into(), artist: "Slowdive".into(), year: Some(1993), track_count: Some(10) };
        let (s, r) = score_album(&query, &c);
        assert!(s > 0.98, "{s} {r:?}");
        c.title = "Pygmalion".into();
        assert!(score_album(&query, &c).0 < MIN_SCORE);
    }

    #[test]
    fn ranking_prefers_priority_within_bucket() {
        let order = [RemoteProvider::Bandcamp, RemoteProvider::Youtube];
        assert!(rank_key(0.91, RemoteProvider::Bandcamp, &order) < rank_key(0.93, RemoteProvider::Youtube, &order));
        assert!(rank_key(0.99, RemoteProvider::Youtube, &order) < rank_key(0.80, RemoteProvider::Bandcamp, &order));
    }
}
