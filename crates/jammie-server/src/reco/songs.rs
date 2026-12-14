//! Song-to-song similarity (Last.fm's similar tracks, else Deezer's artist radio), Last.fm's
//! genre charts, and what you've already heard on Last.fm.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures::future::join_all;
use jammie_api::*;
use jammie_core::text;
use jammie_sources::matcher::{CONFIDENT, TrackQuery, resolve_track_first};

use crate::state::AppState;

/// A song similar to one of the radio's songs.
#[derive(Clone)]
pub(crate) struct SimilarSong {
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<i64>,
    /// 0..1
    pub score: f32,
    pub why: String,
}

fn song_key(artist: &str, title: &str) -> String {
    format!("{}|{}", text::compact_artist_key(artist), text::match_key(&text::clean_title(title)))
}

/// Songs similar to these, most similar first (several seeds agreeing rank higher).
pub(crate) async fn similar_songs(s: &AppState, songs: &[SongRef]) -> Vec<SimilarSong> {
    let integ = s.integrations.get(&s.settings);
    let seeds: Vec<&SongRef> = songs.iter().take(5).collect();
    let own: HashSet<String> = seeds.iter().map(|x| song_key(&x.artist, &x.title)).collect();
    let jobs = seeds.iter().map(|seed| {
        let integ = integ.clone();
        async move {
            if let Some(lfm) = integ.meta.lastfm.as_ref()
                && let Ok(list) = lfm.similar_tracks(&seed.artist, &seed.title, 50).await
                && !list.is_empty()
            {
                return list
                    .into_iter()
                    .map(|t| SimilarSong {
                        title: t.name,
                        artist: t.artist,
                        duration_ms: t.duration_ms,
                        score: t.score.clamp(0.0, 1.0),
                        why: format!("Similar to {} (Last.fm)", seed.title),
                    })
                    .collect::<Vec<_>>();
            }
            // No Last.fm, or it doesn't know the song: Deezer's radio of the song's artist.
            let list = integ.meta.deezer.artist_radio(&seed.artist).await.unwrap_or_default();
            let n = list.len().max(1) as f32;
            list.into_iter()
                .enumerate()
                .map(|(i, t)| SimilarSong {
                    title: t.title,
                    artist: if t.artist.name.is_empty() { seed.artist.clone() } else { t.artist.name },
                    duration_ms: (t.duration > 0).then_some(t.duration * 1000),
                    score: 0.8 - 0.5 * i as f32 / n,
                    why: format!("Like {} (Deezer {} radio)", seed.title, seed.artist),
                })
                .collect()
        }
    });
    let lists = join_all(jobs.map(|j| tokio::time::timeout(Duration::from_secs(10), j))).await;
    let mut merged: HashMap<String, SimilarSong> = HashMap::new();
    for list in lists.into_iter().flatten() {
        for t in list {
            let key = song_key(&t.artist, &t.title);
            if own.contains(&key) {
                continue;
            }
            match merged.get_mut(&key) {
                // 1 - Π(1 - score): agreement between seeds counts.
                Some(e) => e.score = 1.0 - (1.0 - e.score) * (1.0 - t.score),
                None => {
                    merged.insert(key, t);
                }
            }
        }
    }
    let mut out: Vec<SimilarSong> = merged.into_values().collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

/// Last.fm's most played songs of these genres (by name), for genre radios: (title, artist, why).
pub(crate) async fn genre_chart(s: &AppState, genres: &[String]) -> Vec<SimilarSong> {
    let integ = s.integrations.get(&s.settings);
    let Some(lfm) = integ.meta.lastfm.clone() else { return vec![] };
    let jobs = genres.iter().take(3).map(|g| {
        let lfm = lfm.clone();
        async move {
            let list = lfm.tag_top_tracks(g, 100).await.unwrap_or_default();
            let n = list.len().max(1) as f32;
            list.into_iter()
                .enumerate()
                .map(|(i, t)| SimilarSong {
                    title: t.name,
                    artist: t.artist,
                    duration_ms: t.duration_ms,
                    score: 0.9 - 0.5 * i as f32 / n,
                    why: format!("#{} in {g} on Last.fm", i + 1),
                })
                .collect::<Vec<_>>()
        }
    });
    join_all(jobs.map(|j| tokio::time::timeout(Duration::from_secs(10), j))).await.into_iter().flatten().flatten().collect()
}

/// Artists you've scrobbled on Last.fm (compact keys), so "new to you" really is. Empty
/// without a connected Last.fm account.
pub(crate) async fn heard_on_lastfm(s: &AppState) -> HashSet<String> {
    let integ = s.integrations.get(&s.settings);
    let (Some(lfm), Some(user)) = (integ.meta.lastfm.as_ref(), s.settings.get().integrations.lastfm_username.clone()) else {
        return HashSet::new();
    };
    match tokio::time::timeout(Duration::from_secs(10), lfm.user_top_artists(&user, 1000)).await {
        Ok(Ok(names)) => names.iter().map(|n| text::compact_artist_key(n)).collect(),
        _ => HashSet::new(),
    }
}

/// Streamable matches for songs (by that artist), in order, up to `want`.
pub(crate) async fn resolve(s: &AppState, songs: &[SimilarSong], want: usize, feature: &str, weight: f32) -> Vec<RadioTrack> {
    if want == 0 || songs.is_empty() {
        return vec![];
    }
    let sources = s.integrations.get(&s.settings).sources.clone();
    // A few spare lookups for songs no provider has.
    let jobs = songs.iter().take(want + want / 2 + 2).map(|t| {
        let sources = sources.clone();
        async move {
            let q = TrackQuery { title: t.title.clone(), artist: t.artist.clone(), duration_ms: t.duration_ms, ..Default::default() };
            let m = resolve_track_first(&sources, &q, |r| r.score >= CONFIDENT && r.track.streamable && text::same_artist(&r.track.artist, &t.artist)).await?;
            let reason = Reason { feature: feature.into(), label: t.why.clone(), contribution: weight * t.score, value: t.score };
            Some(RadioTrack { track: None, remote: Some(m.track), score: reason.contribution, reasons: vec![reason] })
        }
    });
    let mut out: Vec<RadioTrack> =
        join_all(jobs.map(|j| tokio::time::timeout(super::discover::LOOKUP_TIMEOUT, j))).await.into_iter().flatten().flatten().collect();
    out.truncate(want);
    out
}
