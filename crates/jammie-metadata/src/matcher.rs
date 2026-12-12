//! Album identification against MusicBrainz, in the spirit of beets' autotagger.
//!
//! A local album (tags + durations + optional fingerprints) is compared with candidate
//! releases. Tracks are paired by an optimal assignment (Hungarian algorithm) on a per-track
//! distance; the album distance is a weighted mean of named components, every one of which is
//! reported so the UI can explain *why* a candidate scored the way it did.

use std::collections::{BTreeMap, HashSet};

use jammie_core::{Result, text};
use serde::{Deserialize, Serialize};

use crate::acoustid::AcoustId;
use crate::musicbrainz::{MbRelease, MusicBrainz, credit_string};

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

    // 2. AcoustID votes: which releases contain the most of our fingerprinted tracks?
    if let Some(ac) = acoustid {
        let mut votes: BTreeMap<String, f32> = BTreeMap::new();
        let step = (fingerprints.len() / 5).max(1);
        for (_, fp, secs) in fingerprints.iter().step_by(step).take(6) {
            match ac.lookup(fp, *secs).await {
                Ok(matches) => {
                    for m in matches.iter().filter(|m| m.score >= 0.5).take(3) {
                        for rec in &m.recordings {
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

    // 3. Text search, pre-ranked cheaply by summary data.
    if !local.title.trim().is_empty() {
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
            Ok(release) => results.push(score_release(local, &release)),
            Err(e) => tracing::debug!(release = %id, error = %e, "release lookup failed"),
        }
    }
    results.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    results.truncate(limit.max(1));
    Ok(results)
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
