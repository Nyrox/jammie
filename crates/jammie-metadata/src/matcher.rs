//! Album identification against MusicBrainz, in the spirit of beets' autotagger.
//!
//! A local album (tags + durations + optional fingerprints) is compared with candidate
//! releases. Tracks are paired by an optimal assignment (Hungarian algorithm) on a per-track
//! distance; the album distance is a weighted mean of named components, every one of which is
//! reported so the UI can explain *why* a candidate scored the way it did.

use std::collections::{BTreeMap, HashMap, HashSet};

use jammie_core::{Result, text};
use serde::{Deserialize, Serialize};

use crate::acoustid::AcoustId;
use crate::musicbrainz::{MbRelease, MbReleaseSummary, MusicBrainz, credit_string};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalTrack {
    /// Caller's identifier for the track (e.g. track/source id).
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<i64>,
    pub disc: i32,
    pub number: Option<i32>,
    pub mb_recording_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalAlbum {
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    pub track_count: Option<i32>,
    pub tracks: Vec<LocalTrack>,
    pub mb_release_id: Option<String>,
    pub mb_release_group_id: Option<String>,
    pub barcode: Option<String>,
    pub catalog_number: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DistancePart {
    pub name: String,
    /// 0 = perfect, 1 = worst.
    pub value: f32,
    pub weight: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TrackAssignment {
    pub local_key: String,
    pub disc: i32,
    pub position: i32,
    pub number: String,
    pub mb_track_id: String,
    pub recording_id: String,
    pub title: String,
    pub length_ms: Option<i64>,
    pub distance: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MissingTrack {
    pub disc: i32,
    pub position: i32,
    pub title: String,
    pub length_ms: Option<i64>,
    pub recording_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReleaseMatch {
    pub release: MbRelease,
    /// 0..1, higher is better.
    pub score: f32,
    pub distance: Vec<DistancePart>,
    pub mapping: Vec<TrackAssignment>,
    /// Local track keys with no counterpart on the release.
    pub extra_local: Vec<String>,
    /// Release tracks with no local counterpart.
    pub missing: Vec<MissingTrack>,
}

/// Track pairs farther apart than this are treated as unmatched (bonus tracks, wrong songs).
const PAIR_THRESHOLD: f64 = 0.5;

fn is_various(s: &str) -> bool {
    let k = text::match_key(s);
    matches!(k.as_str(), "various artists" | "various" | "va" | "v a" | "verschiedene interpreten" | "artistes divers")
}

/// Distance between a local track and a release track (0..1), with per-component weights.
fn track_distance(local: &LocalTrack, disc: i32, mbt: &crate::musicbrainz::MbTrack, album_is_va: bool) -> f64 {
    let mut num = 0.0;
    let mut den = 0.0;
    let mut add = |v: f64, w: f64| {
        num += v * w;
        den += w;
    };
    // Title (noise-insensitive).
    add(1.0 - text::title_similarity(&local.title, &mbt.title), 3.0);
    // Live / remix / acoustic … must agree.
    // A live/remix/acoustic recording is a different recording, not a noisy title.
    if text::version_markers(&local.title) != text::version_markers(&mbt.title) {
        add(1.0, 4.0);
    }
    // Duration: 0 within 10 s grace, linearly worse up to 30 s beyond.
    if let (Some(a), Some(b)) = (local.duration_ms, mbt.length_ms) {
        let diff = ((a - b).abs() as f64) / 1000.0;
        add(((diff - 10.0).max(0.0) / 30.0).min(1.0), 3.0);
    }
    // Position.
    if let Some(n) = local.number {
        add(if n == mbt.position && (local.disc == disc || local.disc <= 0) { 0.0 } else { 1.0 }, 1.0);
    }
    // Recording id from tags is near-conclusive.
    if let Some(r) = local.mb_recording_id.as_deref().filter(|r| !r.is_empty()) {
        add(if r == mbt.recording_id { 0.0 } else { 1.0 }, 4.0);
    }
    // Per-track artist matters on compilations.
    if album_is_va
        && let Some(a) = local.artist.as_deref()
    {
        add(1.0 - text::artist_similarity(a, &credit_string(&mbt.artist_credit)), 1.0);
    }
    if den == 0.0 { 1.0 } else { num / den }
}

/// Score one candidate release against the local album.
pub fn score_release(local: &LocalAlbum, release: &MbRelease) -> ReleaseMatch {
    let rel_tracks: Vec<(i32, &crate::musicbrainz::MbTrack)> = release.tracks().map(|(m, t)| (m.position, t)).collect();
    let rel_artist = release.artist();
    let album_is_va = is_various(&local.artist) || is_various(&rel_artist);

    // ---- optimal track assignment ----
    let n = local.tracks.len();
    let m = rel_tracks.len();
    let size = n.max(m);
    let mut cost = vec![vec![1.0f64; size]; size];
    for (i, lt) in local.tracks.iter().enumerate() {
        for (j, (disc, mt)) in rel_tracks.iter().enumerate() {
            cost[i][j] = track_distance(lt, *disc, mt, album_is_va);
        }
    }
    let assignment = if size == 0 { vec![] } else { hungarian(&cost) };
    let mut mapping = Vec::new();
    let mut used_local = HashSet::new();
    let mut used_rel = HashSet::new();
    let mut pair_sum = 0.0;
    for (i, &j) in assignment.iter().enumerate() {
        if i >= n || j >= m {
            continue;
        }
        let d = cost[i][j];
        if d > PAIR_THRESHOLD {
            continue;
        }
        let (disc, mt) = rel_tracks[j];
        used_local.insert(i);
        used_rel.insert(j);
        pair_sum += d;
        mapping.push(TrackAssignment {
            local_key: local.tracks[i].key.clone(),
            disc,
            position: mt.position,
            number: mt.number.clone(),
            mb_track_id: mt.id.clone(),
            recording_id: mt.recording_id.clone(),
            title: mt.title.clone(),
            length_ms: mt.length_ms,
            distance: d as f32,
        });
    }
    mapping.sort_by_key(|a| (a.disc, a.position));
    let extra_local: Vec<String> =
        (0..n).filter(|i| !used_local.contains(i)).map(|i| local.tracks[i].key.clone()).collect();
    let missing: Vec<MissingTrack> = (0..m)
        .filter(|j| !used_rel.contains(j))
        .map(|j| {
            let (disc, t) = rel_tracks[j];
            MissingTrack {
                disc,
                position: t.position,
                title: t.title.clone(),
                length_ms: t.length_ms,
                recording_id: t.recording_id.clone(),
            }
        })
        .collect();

    // ---- album components ----
    let mut parts: Vec<DistancePart> = Vec::new();
    let mut part = |name: &str, value: f64, weight: f64| {
        parts.push(DistancePart { name: name.into(), value: value.clamp(0.0, 1.0) as f32, weight: weight as f32 });
    };

    part("album", 1.0 - text::title_similarity(&local.title, &release.title), 3.0);
    if text::version_markers(&local.title) != text::version_markers(&release.title) {
        part("album_version", 1.0, 2.0);
    }
    let artist_d = if is_various(&local.artist) && is_various(&rel_artist) {
        0.0
    } else if local.artist.trim().is_empty() {
        0.5
    } else {
        1.0 - text::artist_similarity(&local.artist, &rel_artist)
            .max(release.artist_credit.iter().map(|c| text::artist_similarity(&local.artist, &c.artist_name)).fold(0.0, f64::max))
    };
    part("artist", artist_d, 3.0);

    let matched = mapping.len() as f64;
    part("tracks", if matched > 0.0 { pair_sum / matched } else { 1.0 }, 4.0);
    part("missing_tracks", if m > 0 { missing.len() as f64 / m as f64 } else { 1.0 }, 2.0);
    part("unmatched_tracks", if n > 0 { extra_local.len() as f64 / n as f64 } else { 0.0 }, 2.0);

    if let Some(y) = local.year {
        let diffs = [release.year(), release.original_year()].into_iter().flatten().map(|ry| (ry - y).abs()).min();
        if let Some(d) = diffs {
            part("year", (d.min(10) as f64) / 10.0, 1.0);
        }
    }
    if let Some(b) = local.barcode.as_deref().filter(|b| !b.trim().is_empty()) {
        let norm = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>().trim_start_matches('0').to_string();
        match release.barcode.as_deref() {
            Some(rb) if norm(rb) == norm(b) && !norm(b).is_empty() => part("barcode", 0.0, 3.0),
            _ => part("barcode", 1.0, 0.5),
        }
    }
    if let Some(c) = local.catalog_number.as_deref().filter(|c| !c.trim().is_empty()) {
        let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        let hit = release.labels.iter().filter_map(|l| l.catalog_number.as_deref()).any(|rc| norm(rc) == norm(c));
        part("catalog_number", if hit { 0.0 } else { 1.0 }, if hit { 1.5 } else { 0.3 });
    }
    if let Some(l) = local.label.as_deref().filter(|l| !l.trim().is_empty()) {
        let best = release.labels.iter().filter_map(|x| x.name.as_deref()).map(|x| text::artist_similarity(l, x)).fold(0.0, f64::max);
        part("label", 1.0 - best, 0.3);
    }
    if let Some(id) = local.mb_release_id.as_deref().filter(|s| !s.is_empty()) {
        part("release_id", if id == release.id { 0.0 } else { 1.0 }, if id == release.id { 6.0 } else { 1.0 });
    }
    if let Some(id) = local.mb_release_group_id.as_deref().filter(|s| !s.is_empty()) {
        part("release_group", if id == release.release_group.id { 0.0 } else { 1.0 }, 2.0);
    }
    let status_d = match release.status.as_deref() {
        Some("Official") | None => 0.0,
        Some("Promotion") => 0.5,
        _ => 1.0, // Bootleg, Pseudo-Release, Withdrawn
    };
    part("status", status_d, 0.5);

    let (num, den) = parts.iter().fold((0.0f64, 0.0f64), |(n, d), p| (n + (p.value * p.weight) as f64, d + p.weight as f64));
    let distance = if den > 0.0 { num / den } else { 1.0 };
    ReleaseMatch {
        release: release.clone(),
        score: (1.0 - distance).clamp(0.0, 1.0) as f32,
        distance: parts,
        mapping,
        extra_local,
        missing,
    }
}

/// Full identification pipeline: tagged ids → AcoustID votes → MusicBrainz search, then score
/// each candidate release. Best first.
pub async fn identify(
    mb: &MusicBrainz,
    acoustid: Option<&AcoustId>,
    local: &LocalAlbum,
    fingerprints: &[(String, String, u32)],
    limit: usize,
) -> Result<Vec<ReleaseMatch>> {
    const MAX_LOOKUPS: usize = 10;
    // Ordered, de-duplicated candidate release ids.
    let mut candidates: Vec<String> = Vec::new();
    let push = |id: &str, c: &mut Vec<String>| {
        if !id.is_empty() && !c.iter().any(|x| x == id) {
            c.push(id.to_string());
        }
    };
    let local_count = local.track_count.map(|c| c as usize).unwrap_or(local.tracks.len());

    // 1. Ids from tags.
    if let Some(id) = local.mb_release_id.as_deref() {
        push(id, &mut candidates);
    }
    if let Some(rg) = local.mb_release_group_id.as_deref().filter(|s| !s.is_empty()) {
        match mb.release_group(rg).await {
            Ok(group) => {
                let mut rels = group.releases.clone();
                rels.sort_by_key(|r| ((r.track_count as i64 - local_count as i64).abs(), r.status.as_deref() != Some("Official")));
                for r in rels.iter().take(4) {
                    push(&r.id, &mut candidates);
                }
            }
            Err(e) => tracing::debug!(error = %e, "release group lookup failed"),
        }
    }

    let loose = is_loose_track(local);

    // 2. AcoustID votes: which releases contain the most of our fingerprinted tracks? The
    //    recordings each track turned out to be also count towards every candidate's score.
    let mut heard: HashMap<String, HashSet<String>> = HashMap::new();
    if let Some(ac) = acoustid {
        let mut votes: BTreeMap<String, f32> = BTreeMap::new();
        let step = (fingerprints.len() / 5).max(1);
        for (key, fp, secs) in fingerprints.iter().step_by(step).take(6) {
            match ac.lookup(fp, *secs).await {
                Ok(matches) => {
                    for m in matches.iter().filter(|m| m.score >= 0.5).take(3) {
                        for rec in &m.recordings {
                            heard.entry(key.clone()).or_default().insert(rec.id.clone());
                            for rid in &rec.release_ids {
                                *votes.entry(rid.clone()).or_default() += m.score;
                            }
                        }
                    }
                }
                Err(e @ (jammie_core::Error::Unauthorized(_) | jammie_core::Error::NotConfigured(_))) => {
                    tracing::warn!(error = %e, "acoustid unavailable");
                    break;
                }
                Err(e) => tracing::debug!(error = %e, "acoustid lookup failed"),
            }
        }
        let mut ranked: Vec<(String, f32)> = votes.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (id, _) in ranked.into_iter().take(4) {
            push(&id, &mut candidates);
        }
    }

    // 2b. A lone song: find the recording, then the releases it is on (the original album first).
    if loose {
        let t = &local.tracks[0];
        let title = strip_artist_prefix(&t.title, &local.artist);
        let artist = if is_various(&local.artist) { "" } else { local.artist.as_str() };
        // "A & B" may be credited to A alone on MusicBrainz (Venus in Furs is The Velvet
        // Underground's, though the album is "The Velvet Underground & Nico"): try A as well.
        let mut tries = vec![artist.to_string()];
        if let Some(first) = first_artist(artist).filter(|f| f != artist) {
            tries.push(first);
        }
        for who in tries {
            let recordings = match mb.search_recordings(&who, &title, 10).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::debug!(error = %e, "musicbrainz recording search failed");
                    continue;
                }
            };
            let mut picks: Vec<(u32, &MbReleaseSummary)> = Vec::new();
            for r in recordings.iter().filter(|r| text::title_similarity(&title, &r.title) >= 0.8 && lengths_close(t.duration_ms, r.length_ms)) {
                let mut releases: Vec<&MbReleaseSummary> = r.releases.iter().collect();
                releases.sort_by_key(|x| release_preference(x));
                picks.extend(releases.into_iter().take(2).map(|x| (release_preference(x), x)));
            }
            if picks.is_empty() {
                continue;
            }
            picks.sort_by_key(|(p, _)| *p);
            for (_, rel) in picks.into_iter().take(6) {
                push(&rel.id, &mut candidates);
            }
            break;
        }
    }

    // 3. Text search, pre-ranked cheaply by summary data.
    if !local.title.trim().is_empty() && !loose {
        let artist = if is_various(&local.artist) { "" } else { local.artist.as_str() };
        match mb.search_releases(artist, &local.title, Some(local_count), 15).await {
            Ok(mut found) => {
                found.sort_by(|a, b| {
                    let s = |r: &crate::musicbrainz::MbReleaseSummary| {
                        let t = text::title_similarity(&local.title, &r.title);
                        let ar = if artist.is_empty() { 0.5 } else { text::artist_similarity(artist, &r.artist()) };
                        let tc = 1.0 - ((r.track_count as f64 - local_count as f64).abs() / local_count.max(1) as f64).min(1.0);
                        let off = if r.status.as_deref() == Some("Official") { 0.05 } else { 0.0 };
                        t * 0.4 + ar * 0.3 + tc * 0.3 + off
                    };
                    s(b).partial_cmp(&s(a)).unwrap_or(std::cmp::Ordering::Equal)
                });
                for r in found.iter().take(6) {
                    push(&r.id, &mut candidates);
                }
            }
            Err(e) => tracing::debug!(error = %e, "musicbrainz search failed"),
        }
    }

    // 4. Fetch + score.
    let mut results = Vec::new();
    for id in candidates.iter().take(MAX_LOOKUPS) {
        match mb.release(id).await {
            Ok(release) => {
                let mut m = if loose { score_loose_track(local, &release) } else { score_release(local, &release) };
                add_fingerprint_evidence(&mut m, &heard);
                results.push(m);
            }
            Err(e) => tracing::debug!(release = %id, error = %e, "release lookup failed"),
        }
    }
    results.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    results.truncate(limit.max(1));
    Ok(results)
}

/// A one-track album named after its only track: a song downloaded on its own, without album
/// information. Identified by the song rather than by an album title that isn't one.
pub fn is_loose_track(local: &LocalAlbum) -> bool {
    let [t] = local.tracks.as_slice() else { return false };
    text::title_similarity(&local.title, &t.title) >= 0.85
        || text::title_similarity(&strip_artist_prefix(&local.title, &local.artist), &strip_artist_prefix(&t.title, &local.artist)) >= 0.85
}

/// The first artist of a joined credit ("A & B", "A, B", "A x B", "A feat. B"), if it is one.
pub fn first_artist(credit: &str) -> Option<String> {
    // Matched in the original text: lowercasing can change byte offsets outside ASCII.
    [" & ", ", ", " x ", " X ", " feat. ", " Feat. ", " ft. ", " Ft. ", " featuring ", " Featuring ", " and "]
        .iter()
        .filter_map(|sep| credit.find(sep))
        .min()
        .map(|i| credit[..i].trim().to_string())
        .filter(|f| !f.is_empty())
}

/// "Artist - Title" → "Title" when the prefix is the artist (how uploads are often named).
pub fn strip_artist_prefix(title: &str, artist: &str) -> String {
    for sep in [" - ", " – ", " — "] {
        if let Some((a, rest)) = title.split_once(sep) {
            if !artist.trim().is_empty() && text::artist_similarity(a, artist) >= 0.85 && !rest.trim().is_empty() {
                return rest.trim().to_string();
            }
        }
    }
    title.trim().to_string()
}

/// Both lengths known and more than 15 s apart: different recordings. A local file of 35 s or
/// less is likely a preview clip, so its length says nothing.
fn lengths_close(local: Option<i64>, mb: Option<i64>) -> bool {
    match (local, mb) {
        (Some(a), Some(b)) if a > 35_000 => (a - b).abs() <= 15_000,
        _ => true,
    }
}

/// Which release of a recording to file a lone song under (lower is better): official studio
/// albums first, then EPs and singles, then compilations, live albums and the like; earliest first.
fn release_preference(r: &MbReleaseSummary) -> u32 {
    let official = if r.status.as_deref().is_none_or(|s| s == "Official") { 0 } else { 1 };
    let (primary, secondary) = r.release_group.as_ref().map_or((None, 0), |g| (g.primary_type.as_deref(), g.secondary_types.len()));
    let kind = match primary {
        Some("Album") => 0,
        Some("EP") => 1,
        Some("Single") => 2,
        _ => 3,
    } + if secondary > 0 { 4 } else { 0 };
    let year = r.date.as_deref().and_then(jammie_core::time::year_of).map_or(9999, |y| y.clamp(1000, 9999) as u32);
    (official * 8 + kind) * 10_000 + year
}

/// Score a release for a lone song: how well the song, its artist and the kind of release fit.
/// Album title, track count and missing tracks don't apply (the "album" was the song itself).
pub fn score_loose_track(local: &LocalAlbum, release: &MbRelease) -> ReleaseMatch {
    let as_release = LocalAlbum {
        title: release.title.clone(),
        artist: local.artist.clone(),
        tracks: local.tracks.iter().map(|t| LocalTrack { title: strip_artist_prefix(&t.title, &local.artist), ..t.clone() }).collect(),
        ..Default::default()
    };
    let mut m = score_release(&as_release, release);
    m.distance.retain(|p| !matches!(p.name.as_str(), "album" | "album_version" | "missing_tracks" | "year"));
    // Within an album, position and length can carry a pairing; for one song the title has to
    // match. A clearly different title is a different song, not a pairing.
    let song = as_release.tracks.first().map(|t| t.title.as_str()).unwrap_or_default();
    let mut title_sim = m.mapping.first().map_or(0.0, |a| text::title_similarity(song, &a.title));
    if title_sim < 0.6 {
        m.extra_local.extend(m.mapping.drain(..).map(|a| a.local_key));
        title_sim = 0.0;
        for p in m.distance.iter_mut().filter(|p| p.name == "tracks" || p.name == "unmatched_tracks") {
            p.value = 1.0;
        }
    }
    m.distance.push(DistancePart { name: "song".into(), value: (1.0 - title_sim) as f32, weight: 5.0 });
    let rg = &release.release_group;
    let kind = match rg.primary_type.as_deref() {
        _ if !rg.secondary_types.is_empty() => 0.6, // compilation, live, soundtrack, remix…
        Some("Album") => 0.0,
        Some("EP") => 0.2,
        Some("Single") => 0.25,
        _ => 0.4,
    };
    m.distance.push(DistancePart { name: "release_type".into(), value: kind, weight: 1.0 });
    // Prefer the first edition of the release group over later reissues.
    if let (Some(y), Some(first)) = (release.year(), release.original_year()) {
        m.distance.push(DistancePart { name: "edition".into(), value: ((y - first).clamp(0, 10) as f32) / 10.0, weight: 0.3 });
    }
    rescore(&mut m);
    m
}

/// Audio fingerprints are the strongest evidence: the share of fingerprinted tracks whose
/// AcoustID recordings are the release track they were paired with.
fn add_fingerprint_evidence(m: &mut ReleaseMatch, heard: &HashMap<String, HashSet<String>>) {
    let known: Vec<&String> = heard.iter().filter(|(_, recs)| !recs.is_empty()).map(|(k, _)| k).collect();
    if known.is_empty() {
        return;
    }
    let agree = known
        .iter()
        .filter(|k| m.mapping.iter().any(|a| &a.local_key == **k && heard[**k].contains(&a.recording_id)))
        .count();
    m.distance.push(DistancePart { name: "fingerprints".into(), value: 1.0 - agree as f32 / known.len() as f32, weight: 4.0 });
    rescore(m);
}

/// Recompute the score from the distance parts (weighted mean).
fn rescore(m: &mut ReleaseMatch) {
    let (num, den) = m.distance.iter().fold((0.0f64, 0.0f64), |(n, d), p| (n + (p.value * p.weight) as f64, d + p.weight as f64));
    let distance = if den > 0.0 { num / den } else { 1.0 };
    m.score = (1.0 - distance).clamp(0.0, 1.0) as f32;
}

/// Hungarian algorithm (Kuhn–Munkres) for a square cost matrix. Returns, for each row, the
/// assigned column. O(n³).
pub fn hungarian(cost: &[Vec<f64>]) -> Vec<usize> {
    let n = cost.len();
    if n == 0 {
        return vec![];
    }
    let inf = f64::INFINITY;
    // 1-indexed potentials as in the classic e-maxx formulation.
    let mut u = vec![0.0; n + 1];
    let mut v = vec![0.0; n + 1];
    let mut p = vec![0usize; n + 1];
    let mut way = vec![0usize; n + 1];
    for i in 1..=n {
        p[0] = i;
        let mut j0 = 0usize;
        let mut minv = vec![inf; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[j0] = true;
            let i0 = p[j0];
            let mut delta = inf;
            let mut j1 = 0usize;
            for j in 1..=n {
                if !used[j] {
                    let cur = cost[i0 - 1][j - 1] - u[i0] - v[j];
                    if cur < minv[j] {
                        minv[j] = cur;
                        way[j] = j0;
                    }
                    if minv[j] < delta {
                        delta = minv[j];
                        j1 = j;
                    }
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[p[j]] += delta;
                    v[j] -= delta;
                } else {
                    minv[j] -= delta;
                }
            }
            j0 = j1;
            if p[j0] == 0 {
                break;
            }
        }
        loop {
            let j1 = way[j0];
            p[j0] = p[j1];
            j0 = j1;
            if j0 == 0 {
                break;
            }
        }
    }
    let mut ans = vec![0usize; n];
    for j in 1..=n {
        if p[j] > 0 {
            ans[p[j] - 1] = j - 1;
        }
    }
    ans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::musicbrainz::parse_release;

    fn loveless() -> MbRelease {
        parse_release(include_str!("../tests/fixtures/mb_release_loveless.json")).unwrap()
    }

    fn local_from(release: &MbRelease) -> LocalAlbum {
        LocalAlbum {
            title: release.title.clone(),
            artist: "My Bloody Valentine".into(),
            year: Some(1991),
            track_count: Some(release.track_count() as i32),
            tracks: release
                .tracks()
                .map(|(m, t)| LocalTrack {
                    key: format!("k{}-{}", m.position, t.position),
                    title: t.title.clone(),
                    artist: None,
                    duration_ms: t.length_ms.map(|l| l + 1500),
                    disc: m.position,
                    number: Some(t.position),
                    mb_recording_id: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    /// One song downloaded on its own: a one-track "album" named after the track.
    fn loose(rel: &MbRelease, title: &str, file_title: &str, length_delta: i64) -> LocalAlbum {
        let t = rel.tracks().map(|(_, t)| t).find(|t| t.title == title).unwrap();
        LocalAlbum {
            title: file_title.into(),
            artist: "My Bloody Valentine".into(),
            year: Some(2016), // upload year, not the release's
            track_count: Some(1),
            tracks: vec![LocalTrack {
                key: "k".into(),
                title: file_title.into(),
                artist: None,
                duration_ms: t.length_ms.map(|l| l + length_delta),
                disc: 1,
                number: None,
                mb_recording_id: None,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn loose_tracks_are_recognised() {
        let rel = loveless();
        assert!(is_loose_track(&loose(&rel, "Sometimes", "Sometimes", 0)));
        assert!(is_loose_track(&loose(&rel, "Sometimes", "My Bloody Valentine - Sometimes", 0)));
        let mut one_of_album = loose(&rel, "Sometimes", "Sometimes", 0);
        one_of_album.title = "Loveless".into();
        assert!(!is_loose_track(&one_of_album), "a real album with one track present");
        assert!(!is_loose_track(&local_from(&rel)));
        assert_eq!(strip_artist_prefix("My Bloody Valentine - Sometimes", "My Bloody Valentine"), "Sometimes");
        assert_eq!(strip_artist_prefix("Mayhem - Eggs", "Death Grips"), "Mayhem - Eggs", "prefix isn't the artist");
        assert_eq!(first_artist("The Velvet Underground & Nico").as_deref(), Some("The Velvet Underground"));
        assert_eq!(first_artist("jude reuben, PinkPantheress, Snow Strippers").as_deref(), Some("jude reuben"));
        assert_eq!(first_artist("100 gecs feat. Fall Out Boy").as_deref(), Some("100 gecs"));
        assert_eq!(first_artist("Aphex Twin"), None);
        assert_eq!(first_artist("İlhan Erşahin & Wax Poetic").as_deref(), Some("İlhan Erşahin"), "non-ASCII before the separator");
    }

    #[test]
    fn a_lone_song_matches_its_album() {
        let rel = loveless();
        let local = loose(&rel, "Sometimes", "My Bloody Valentine - Sometimes", 2_000);
        let as_album = score_release(&local, &rel);
        let as_song = score_loose_track(&local, &rel);
        assert!(as_song.score >= 0.8, "the song is on the album: {} {:?}", as_song.score, as_song.distance);
        assert!(as_song.score > as_album.score + 0.1, "song {} vs album {}", as_song.score, as_album.score);
        assert_eq!(as_song.mapping.len(), 1);
        assert_eq!(as_song.mapping[0].title, "Sometimes");
        assert!(!as_song.distance.iter().any(|p| p.name == "missing_tracks"));
    }

    #[test]
    fn a_different_song_does_not_match() {
        let rel = loveless();
        let mut local = loose(&rel, "Sometimes", "Kool Thing", 0);
        local.tracks[0].duration_ms = Some(240_000);
        let m = score_loose_track(&local, &rel);
        assert!(m.score < 0.6, "{} {:?} {:?}", m.score, m.mapping.iter().map(|a| (&a.title, a.distance)).collect::<Vec<_>>(), m.distance);
    }

    #[test]
    fn fingerprints_confirm_or_contradict() {
        let rel = loveless();
        let local = loose(&rel, "Sometimes", "Sometimes", 0);
        let base = score_loose_track(&local, &rel);
        let rec = base.mapping[0].recording_id.clone();
        let mut confirmed = base.clone();
        add_fingerprint_evidence(&mut confirmed, &HashMap::from([("k".to_string(), HashSet::from([rec]))]));
        let mut contradicted = base.clone();
        add_fingerprint_evidence(&mut contradicted, &HashMap::from([("k".to_string(), HashSet::from(["another-recording".to_string()]))]));
        let mut silent = base.clone();
        add_fingerprint_evidence(&mut silent, &HashMap::new());
        assert!(confirmed.score >= base.score && contradicted.score < base.score - 0.2, "{} {} {}", confirmed.score, base.score, contradicted.score);
        // A weaker title match that the audio confirms beats one the audio contradicts.
        let mut fuzzy = loose(&rel, "Sometimes", "Somtimes", 0);
        fuzzy.tracks[0].duration_ms = None;
        let weak = score_loose_track(&fuzzy, &rel);
        let mut weak_confirmed = weak.clone();
        add_fingerprint_evidence(&mut weak_confirmed, &HashMap::from([("k".to_string(), HashSet::from([weak.mapping.first().map(|a| a.recording_id.clone()).unwrap_or_default()]))]));
        assert!(weak_confirmed.score > weak.score, "{} vs {}", weak_confirmed.score, weak.score);
        assert_eq!(silent.score, base.score, "no fingerprint results: no evidence either way");
    }

    #[test]
    fn original_albums_are_preferred() {
        let rel = |primary: &str, secondary: &[&str], date: &str| MbReleaseSummary {
            status: Some("Official".into()),
            date: Some(date.into()),
            release_group: Some(crate::musicbrainz::MbReleaseGroupSummary {
                primary_type: Some(primary.into()),
                secondary_types: secondary.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let album_1967 = release_preference(&rel("Album", &[], "1967-03-12"));
        let album_2013 = release_preference(&rel("Album", &[], "2013-10-28"));
        let single = release_preference(&rel("Single", &[], "1966-01-01"));
        let best_of = release_preference(&rel("Album", &["Compilation"], "1960-01-01"));
        assert!(album_1967 < album_2013 && album_2013 < single && single < best_of);
    }

    #[test]
    fn hungarian_finds_optimum() {
        let c = vec![vec![4.0, 1.0, 3.0], vec![2.0, 0.0, 5.0], vec![3.0, 2.0, 2.0]];
        let a = hungarian(&c);
        let total: f64 = a.iter().enumerate().map(|(i, &j)| c[i][j]).sum();
        assert_eq!(total, 5.0);
    }

    #[test]
    fn perfect_match_scores_high() {
        let rel = loveless();
        let m = score_release(&local_from(&rel), &rel);
        assert!(m.score > 0.95, "score {}", m.score);
        assert_eq!(m.mapping.len(), 11);
        assert!(m.missing.is_empty() && m.extra_local.is_empty());
        assert_eq!(m.mapping[0].title, "Only Shallow");
    }

    #[test]
    fn shuffled_and_noisy_titles_still_map() {
        let rel = loveless();
        let mut local = local_from(&rel);
        local.tracks.reverse();
        for t in &mut local.tracks {
            t.number = None;
            t.title = format!("{} (Remastered)", t.title.to_uppercase());
        }
        local.title = "Loveless [Remastered]".into();
        let m = score_release(&local, &rel);
        assert_eq!(m.mapping.len(), 11);
        for a in &m.mapping {
            let lt = local.tracks.iter().find(|t| t.key == a.local_key).unwrap();
            assert!(lt.title.to_lowercase().starts_with(&a.title.to_lowercase()));
        }
        assert!(m.score > 0.85, "score {}", m.score);
    }

    #[test]
    fn missing_track_is_reported() {
        let rel = loveless();
        let mut local = local_from(&rel);
        let removed = local.tracks.remove(4);
        let m = score_release(&local, &rel);
        assert_eq!(m.missing.len(), 1);
        assert_eq!(m.missing[0].position, 5);
        assert!(!m.mapping.iter().any(|a| a.local_key == removed.key));
        let full = score_release(&local_from(&rel), &rel);
        assert!(m.score < full.score);
        assert!(m.score > 0.8);
    }

    #[test]
    fn bonus_track_is_extra() {
        let rel = loveless();
        let mut local = local_from(&rel);
        local.tracks.push(LocalTrack {
            key: "bonus".into(),
            title: "Glider (Full Length Version)".into(),
            duration_ms: Some(600_000),
            disc: 1,
            number: Some(12),
            ..Default::default()
        });
        let m = score_release(&local, &rel);
        assert_eq!(m.extra_local, vec!["bonus".to_string()]);
        assert_eq!(m.mapping.len(), 11);
    }

    #[test]
    fn prefers_matching_edition() {
        let single_cd = loveless();
        let deluxe = parse_release(include_str!("../tests/fixtures/mb_release_loveless_2cd.json")).unwrap();
        let local = local_from(&single_cd);
        let a = score_release(&local, &single_cd);
        let b = score_release(&local, &deluxe);
        assert!(a.score > b.score, "1CD {} vs 2CD {}", a.score, b.score);
        assert!(!b.missing.is_empty());
        // …and the 2CD local album prefers the 2CD release.
        let local2 = local_from(&deluxe);
        assert!(score_release(&local2, &deluxe).score > score_release(&local2, &single_cd).score);
    }

    #[test]
    fn live_versions_do_not_match_studio() {
        let rel = loveless();
        let mut local = local_from(&rel);
        for t in &mut local.tracks {
            t.title = format!("{} (Live)", t.title);
            t.duration_ms = t.duration_ms.map(|d| d + 45_000);
        }
        local.title = "Loveless (Live)".into();
        let m = score_release(&local, &rel);
        assert!(m.score < 0.6, "live album scored {}", m.score);
    }

    #[test]
    fn tagged_release_id_dominates() {
        let rel = loveless();
        let mut local = local_from(&rel);
        local.mb_release_id = Some(rel.id.clone());
        local.title = "Completely Different Title".into();
        let m = score_release(&local, &rel);
        assert!(m.distance.iter().any(|p| p.name == "release_id" && p.value == 0.0));
        assert!(m.score > 0.75, "score {}", m.score);
    }

    #[test]
    fn wrong_artist_scores_low() {
        let rel = loveless();
        let mut local = local_from(&rel);
        local.artist = "Slowdive".into();
        for t in &mut local.tracks {
            t.title = "Something Else Entirely".into();
            t.duration_ms = Some(100_000);
        }
        let s = score_release(&local, &rel).score;
        assert!(s < 0.45, "wrong artist scored {s}");
    }
}
