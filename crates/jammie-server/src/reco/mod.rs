//! Explainable recommendations: radio, mixes, similar artists. See docs/RECOMMENDATIONS.md.
//!
//! Nothing here is a black box: a radio is a seed profile (genres, artists, tags, era) plus
//! ten named features, each scored 0..1 and multiplied by a visible weight. Tracks carry the
//! contributions that put them in the list.

pub mod blocked;
pub mod discover;
pub mod genre_vec;
pub mod mixes;
pub mod profile;
pub mod radio;
pub mod similar;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use futures::future::join_all;
use jammie_api::*;
use jammie_core::text;
use jammie_sources::SearchKinds;
use jammie_sources::matcher::{CONFIDENT, TrackQuery, resolve_track};

use crate::error::Res;
use crate::state::AppState;
use crate::util;

/// Named weight presets. Every weight is shown (and editable) in the UI.
///
/// Genre carries the most weight everywhere: freshness and novelty are tie-breakers between
/// tracks that fit, never a way for an off-genre track to outscore one that fits.
pub fn preset_weights(p: RadioPreset) -> RadioWeights {
    match p {
        RadioPreset::Balanced => RadioWeights {
            genre: 1.4,
            same_artist: 0.6,
            similar_artist: 0.9,
            co_listen: 0.7,
            tags: 0.5,
            rating: 0.5,
            popularity: 0.3,
            freshness: 0.2,
            era: 0.3,
            novelty: 0.15,
        },
        RadioPreset::Familiar => RadioWeights {
            genre: 1.2,
            same_artist: 1.0,
            similar_artist: 0.6,
            co_listen: 1.0,
            tags: 0.5,
            rating: 0.9,
            popularity: 0.8,
            freshness: 0.1,
            era: 0.3,
            novelty: 0.0,
        },
        RadioPreset::Discovery => RadioWeights {
            genre: 1.5,
            same_artist: 0.2,
            similar_artist: 1.0,
            co_listen: 0.3,
            tags: 0.4,
            rating: 0.2,
            popularity: 0.0,
            freshness: 0.3,
            era: 0.2,
            novelty: 0.6,
        },
        RadioPreset::DeepCuts => RadioWeights {
            genre: 1.3,
            same_artist: 0.7,
            similar_artist: 0.7,
            co_listen: 0.2,
            tags: 0.4,
            rating: 0.3,
            popularity: -0.4,
            freshness: 0.5,
            era: 0.3,
            novelty: 0.35,
        },
        RadioPreset::Genre => RadioWeights {
            genre: 2.0,
            same_artist: 0.0,
            similar_artist: 0.2,
            co_listen: 0.2,
            tags: 0.2,
            rating: 0.4,
            popularity: 0.15,
            freshness: 0.15,
            era: 0.0,
            novelty: 0.1,
        },
    }
}

pub fn presets() -> Vec<PresetInfo> {
    [
        (RadioPreset::Balanced, "Even mix of genre, artist similarity and listening history."),
        (RadioPreset::Familiar, "Favours what you play often, rate highly and listen to together."),
        (RadioPreset::Discovery, "Favours never-played tracks, new additions and similar artists over the seeds themselves."),
        (RadioPreset::DeepCuts, "Penalises your most played tracks; album tracks and forgotten songs from familiar artists."),
        (RadioPreset::Genre, "Genre first: how firmly a track belongs to the seed genre, by its most precise genres (RateYourMusic first)."),
    ]
    .into_iter()
    .map(|(preset, d)| PresetInfo { preset, weights: preset_weights(preset), description: d.into() })
    .collect()
}

/// Put `remote` tracks evenly among the library `tracks`, keeping the radio at `size`
/// (fewer library tracks).
fn spread(mut tracks: Vec<RadioTrack>, remote: Vec<RadioTrack>, size: usize) -> Vec<RadioTrack> {
    tracks.truncate(size.saturating_sub(remote.len()).max(1));
    let total = tracks.len() + remote.len();
    let every = total as f32 / remote.len().max(1) as f32;
    let mut out = Vec::with_capacity(total);
    let (mut lib, mut rem) = (tracks.into_iter(), remote.into_iter().peekable());
    let mut next_at = every / 2.0;
    for i in 0..total {
        if (i as f32) >= next_at && rem.peek().is_some() {
            out.extend(rem.next());
            next_at += every;
        } else if let Some(t) = lib.next() {
            out.push(t);
        } else {
            out.extend(rem.next());
        }
    }
    out
}

/// Generate a radio: library part from the DB, plus optional remote suggestions from similar
/// artists you don't have yet (streamed, not downloaded).
pub async fn generate(s: &AppState, req: RadioRequest) -> Res<RadioResponse> {
    let started = Instant::now();
    if req.seeds.len() > 50 {
        return Err(jammie_core::Error::invalid("at most 50 seeds").into());
    }
    let r = req.clone();
    let local = s.db.read(move |c| radio::local(c, &r)).await?;
    let mut tracks = local.tracks;
    let mut filtered = local.filtered;

    // Music you don't have: the seeds' artists' songs you're missing and songs by similar
    // artists new to you, about half each, spread through the radio.
    let size = req.size.unwrap_or(radio::DEFAULT_SIZE).clamp(1, radio::MAX_SIZE) as usize;
    let share = radio::discovery_share(&req);
    let want = if share > 0.0 { ((size as f32 * share).round() as usize).clamp(1, size / 2 + 1) } else { 0 };
    if want > 0 && !(local.remote_artists.is_empty() && local.anchor_artists.is_empty()) {
        let n_missing = if local.remote_artists.is_empty() { want } else if local.anchor_artists.is_empty() { 0 } else { want / 2 };
        let n_new = want - n_missing;
        let per_artist = n_missing.div_ceil(local.anchor_artists.len().max(1)).clamp(1, 3);
        // Each artist's lookups have their own time limit; this only guards against a hang.
        let found = tokio::time::timeout(Duration::from_secs(40), async {
            let (missing, new) = futures::join!(
                async { if n_missing > 0 { discover::popular_missing(s, &local.anchor_artists, per_artist, discover::LOOKUP_TIMEOUT).await } else { vec![] } },
                async { if n_new > 0 { remote_suggestions(s, &local.remote_artists, n_new, &local.weights, local.random_seed, discover::LOOKUP_TIMEOUT).await } else { vec![] } },
            );
            (missing, new)
        })
        .await;
        match found {
            Ok((mut missing, new)) => {
                missing.sort_by(|a, b| b.score.total_cmp(&a.score));
                missing.truncate(n_missing.max(want - new.len().min(want)));
                // Alternate the two kinds, without the same song twice.
                let mut remote: Vec<RadioTrack> = Vec::with_capacity(want);
                let (mut m, mut n) = (missing.into_iter(), new.into_iter());
                loop {
                    let (a, b) = (m.next(), n.next());
                    if a.is_none() && b.is_none() {
                        break;
                    }
                    remote.extend(a.into_iter().chain(b));
                }
                let mut seen = HashSet::new();
                remote.retain(|t| t.remote.as_ref().is_some_and(|r| seen.insert((r.provider, r.id.clone()))));
                let _ = discover::drop_owned(s, &mut remote).await;
                if let Ok(blocked) = s.db.read(blocked::Blocked::load).await {
                    remote.retain(|t| t.remote.as_ref().is_none_or(|r| !blocked.track(r)));
                }
                remote.truncate(want);
                if !remote.is_empty() {
                    tracks = spread(tracks, remote, size);
                }
            }
            Err(_) => filtered.push(FilterCount { reason: "music you don't have: lookups timed out".into(), count: 1 }),
        }
    }

    Ok(RadioResponse {
        title: local.title,
        tracks,
        explain: RadioExplain {
            profile: local.profile,
            weights: local.weights,
            candidates: local.candidates,
            filtered,
            took_ms: started.elapsed().as_millis() as i32,
        },
    })
}

pub(crate) async fn remote_suggestions(s: &AppState, artists: &[(String, f32, String)], want: usize, w: &RadioWeights, seed: i64, timeout: Duration) -> Vec<RadioTrack> {
    let integ = s.integrations.get(&s.settings);
    let sources = integ.sources.clone();
    let lastfm = integ.meta.lastfm.clone();
    let jobs = artists.iter().take(want + 2).map(|(name, score, why)| {
        let sources = sources.clone();
        let lastfm = lastfm.clone();
        async move {
            // Pick one of the artist's best-known tracks (Last.fm), else whatever the provider ranks first.
            let picked: Option<RemoteTrack> = if let Some(lfm) = lastfm.as_ref() {
                let top = lfm.artist_top_tracks(name, 5).await.ok()?;
                if top.is_empty() {
                    return None;
                }
                let idx = (util::unit_rand(seed, name) * top.len().min(5) as f64) as usize;
                let t = &top[idx.min(top.len() - 1)];
                let q = TrackQuery { title: t.name.clone(), artist: t.artist.clone(), duration_ms: t.duration_ms, ..Default::default() };
                let found = resolve_track(&sources, &q, &[], 1).await.ok()?;
                // Uploads of the song by someone else (covers, bootlegs) don't count.
                found.into_iter().find(|r| r.score >= CONFIDENT && text::same_artist(&r.track.artist, name)).map(|r| r.track)
            } else {
                let key = text::match_key(name);
                let providers = sources.enabled();
                let p = sources.priority().into_iter().find(|p| *p != RemoteProvider::Spotify && providers.contains(p))?;
                let res = sources.search(p, name, SearchKinds::TRACKS, 10).await.ok()?;
                res.tracks.into_iter().find(|t| t.streamable && text::match_key(&t.artist).contains(&key))
            };
            let t = picked?;
            let sim = Reason { feature: "similar_artist".into(), label: why.clone(), contribution: w.similar_artist * score, value: *score };
            let nov = Reason { feature: "novelty".into(), label: "Not in your library (streamed)".into(), contribution: w.novelty, value: 1.0 };
            Some(RadioTrack { track: None, remote: Some(t), score: sim.contribution + nov.contribution, reasons: vec![sim, nov] })
        }
    });
    // A slow artist only costs its own song.
    let mut out: Vec<RadioTrack> = join_all(jobs.map(|j| tokio::time::timeout(timeout, j))).await.into_iter().flatten().flatten().collect();
    out.truncate(want);
    out
}
