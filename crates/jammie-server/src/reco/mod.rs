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
pub mod songs;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use futures::future::join_all;
use jammie_api::*;
use jammie_core::text;
use jammie_sources::SearchKinds;
use jammie_sources::matcher::{CONFIDENT, TrackQuery, resolve_track_first};

use rusqlite::OptionalExtension;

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
    tracks.truncate(size.saturating_sub(remote.len()));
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
    // Songs to find similar songs for: the request's, and its track seeds.
    let mut song_refs = req.similar_to.clone().unwrap_or_default();
    let track_seeds: Vec<String> = req.seeds.iter().filter(|x| x.kind == SeedKind::Track).map(|x| x.id.clone()).take(5).collect();
    if !track_seeds.is_empty() {
        let found = s
            .db
            .read(move |c| {
                let mut out = Vec::new();
                for id in track_seeds {
                    if let Some(r) = c
                        .query_row("SELECT title, artist_credit FROM tracks WHERE id = ?1", [&id], |r| Ok(SongRef { title: r.get(0)?, artist: r.get(1)? }))
                        .optional()?
                    {
                        out.push(r);
                    }
                }
                Ok(out)
            })
            .await?;
        song_refs.extend(found);
    }
    let years = req.year_from.is_some() || req.year_to.is_some();
    let similar = if song_refs.is_empty() || years { vec![] } else { songs::similar_songs(s, &song_refs).await };
    // Similar songs the library has join the radio's candidates.
    let (owned, missing_similar): (HashMap<String, (f32, String)>, Vec<songs::SimilarSong>) = {
        let list = similar.clone();
        s.db
            .read(move |c| {
                let mut owned = HashMap::new();
                let mut rest = Vec::new();
                for t in list {
                    match crate::api::remote::library_track_by_name(c, &t.artist, &t.title)? {
                        Some(id) => {
                            owned.entry(id).or_insert((t.score, t.why));
                        }
                        None => rest.push(t),
                    }
                }
                Ok((owned, rest))
            })
            .await?
    };
    // Nothing to seed the library side with (an online song nobody knows similar songs for):
    // the library side follows what you've been listening to.
    let mut r = req.clone();
    if req.seeds.is_empty() && owned.is_empty() && !years {
        let since = jammie_core::time::now_ms() - 60 * jammie_core::time::DAY;
        let top = s.db.read(move |c| mixes::top_artists(c, since, 5)).await.unwrap_or_default();
        r.seeds = top.into_iter().map(|id| Seed { kind: SeedKind::Artist, id }).collect();
    }
    let local = s.db.read(move |c| radio::local_with(c, &r, &owned)).await?;
    let mut tracks = local.tracks;
    let mut filtered = local.filtered;
    // Artists you've heard on Last.fm aren't new to you.
    let heard = songs::heard_on_lastfm(s).await;
    let mut remote_artists: Vec<(String, f32, String)> =
        local.remote_artists.iter().filter(|a| !heard.contains(&text::compact_artist_key(&a.0))).cloned().collect();
    // Built from songs alone and few similar songs found: go by their artists instead (their
    // other songs, and similar artists' songs).
    let mut anchor_artists = local.anchor_artists.clone();
    if req.seeds.is_empty() && !song_refs.is_empty() && missing_similar.len() < 10 {
        let artists: Vec<String> = song_refs.iter().map(|x| x.artist.clone()).collect();
        for a in &artists {
            if !anchor_artists.iter().any(|(n, _)| text::same_artist(n, a)) {
                anchor_artists.insert(0, (a.clone(), 1.0));
            }
        }
        let mut similar = songs::similar_artists_of(s, &artists).await;
        similar.retain(|a| !heard.contains(&text::compact_artist_key(&a.0)));
        similar.extend(remote_artists);
        remote_artists = similar;
    }

    // Music you don't have: the seeds' artists' songs you're missing and songs by similar
    // artists new to you, about half each, spread through the radio.
    let size = req.size.unwrap_or(radio::DEFAULT_SIZE).clamp(1, radio::MAX_SIZE) as usize;
    let mut share = radio::discovery_share(&req);
    // Only songs to go on (e.g. autoplay after an online song): similar songs, whatever you have.
    let online_ok = req.discovery.is_none_or(|d| d > 0.0);
    if req.seeds.is_empty() && !song_refs.is_empty() && !years && online_ok {
        share = share.max(0.5);
    }
    let want = if share > 0.0 { ((size as f32 * share).round() as usize).clamp(1, size) } else { 0 };
    // Library tracks too few to fill the rest: let music you don't have make up the difference.
    let want = if req.seeds.is_empty() && !song_refs.is_empty() && !years && online_ok { want.max(size.saturating_sub(tracks.len())) } else { want };
    if want > 0 {
        // Up to four streams, spread evenly: similar songs, the genre's chart (Last.fm), songs
        // by the radio's artists you're missing, songs by similar artists new to you.
        let has_similar = !missing_similar.is_empty();
        let has_chart = !local.seed_genres.is_empty();
        let has_missing = !anchor_artists.is_empty();
        let has_new = !remote_artists.is_empty();
        let streams = [has_similar, has_chart, has_missing, has_new].iter().filter(|x| **x).count().max(1);
        let each = want.div_ceil(streams);
        let w = &local.weights;
        let per_artist = each.div_ceil(anchor_artists.len().max(1)).clamp(1, 3);
        let found = tokio::time::timeout(Duration::from_secs(40), async {
            futures::join!(
                async { if has_similar { songs::resolve(s, &missing_similar, each + 1, "similar_artist", w.similar_artist.max(0.5)).await } else { vec![] } },
                async {
                    if !has_chart {
                        return vec![];
                    }
                    let mut chart = songs::genre_chart(s, &local.seed_genres).await;
                    // A different slice of the chart each time.
                    chart.sort_by(|a, b| util::unit_rand(local.random_seed, &a.title).total_cmp(&util::unit_rand(local.random_seed, &b.title)));
                    let have: Vec<bool> = {
                        let list: Vec<(String, String)> = chart.iter().map(|t| (t.artist.clone(), t.title.clone())).collect();
                        s.db.read(move |c| list.iter().map(|(a, t)| Ok(crate::api::remote::library_track_by_name(c, a, t)?.is_some())).collect::<jammie_core::Result<Vec<_>>>())
                            .await
                            .unwrap_or_default()
                    };
                    let chart: Vec<songs::SimilarSong> = chart.into_iter().enumerate().filter(|(i, _)| !have.get(*i).copied().unwrap_or(false)).map(|(_, t)| t).collect();
                    songs::resolve(s, &chart, each, "genre", w.genre.max(0.5)).await
                },
                async { if has_missing { discover::popular_missing(s, &anchor_artists, per_artist, discover::LOOKUP_TIMEOUT).await } else { vec![] } },
                async { if has_new { remote_suggestions(s, &remote_artists, each, w, local.random_seed, discover::LOOKUP_TIMEOUT).await } else { vec![] } },
            )
        })
        .await;
        match found {
            Ok((similar, chart, mut missing, new)) => {
                missing.sort_by(|a, b| b.score.total_cmp(&a.score));
                // Round-robin the streams, without the same song twice.
                let mut iters: Vec<std::vec::IntoIter<RadioTrack>> = vec![similar.into_iter(), chart.into_iter(), missing.into_iter(), new.into_iter()];
                let mut remote: Vec<RadioTrack> = Vec::with_capacity(want);
                loop {
                    let mut any = false;
                    for it in iters.iter_mut() {
                        if let Some(t) = it.next() {
                            remote.push(t);
                            any = true;
                        }
                    }
                    if !any {
                        break;
                    }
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
    let jobs = artists.iter().take(want + 2).map(|(name, score, why)| {
        let sources = sources.clone();
        async move {
            // One of the artist's best-known songs (Last.fm, else Deezer), else whatever the provider ranks first.
            let top = discover::top_songs(s, name, 5).await;
            let picked: Option<RemoteTrack> = if !top.is_empty() {
                let idx = (util::unit_rand(seed, name) * top.len().min(5) as f64) as usize;
                let t = &top[idx.min(top.len() - 1)];
                let q = TrackQuery { title: t.title.clone(), artist: t.artist.clone(), duration_ms: t.duration_ms, ..Default::default() };
                // Uploads of the song by someone else (covers, bootlegs) don't count.
                resolve_track_first(&sources, &q, |r| r.score >= CONFIDENT && text::same_artist(&r.track.artist, name)).await.map(|r| r.track)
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
