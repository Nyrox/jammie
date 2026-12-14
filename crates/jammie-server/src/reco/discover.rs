//! Discover: music by your artists that you don't have, and music new to you.

use std::time::Duration;

use futures::future::join_all;
use jammie_api::*;
use jammie_core::{Result, text, time};
use jammie_sources::matcher::{CONFIDENT, TrackQuery, resolve_track_first};
use rusqlite::{Connection, params};

use crate::api::remote::{annotate_tracks, library_track_by_name};
use crate::library::summary::parse_album_type;
use crate::state::AppState;

/// Longest one artist's lookups may take before its songs are left out, while someone waits
/// for a radio.
pub(crate) const LOOKUP_TIMEOUT: Duration = Duration::from_secs(12);
/// The same for lists made in the background: Last.fm is throttled and shared with other
/// background work (popularity look-ups at start-up), so lookups can queue for a while.
pub(crate) const BACKGROUND_LOOKUP_TIMEOUT: Duration = Duration::from_secs(90);

/// How soon an empty song list is made again.
const RETRY_EMPTY: Duration = Duration::from_secs(15 * 60);

/// Song lists need many lookups: they are kept for a few hours.
const SONGS_TTL: Duration = Duration::from_secs(6 * 3600);

/// Releases by library artists the library doesn't have (from the background-refreshed
/// discographies), dismissed ones left out. Most popular first (Last.fm play counts); releases
/// without numbers follow, interleaved across artists: each artist's albums and EPs before its
/// singles and the rest, newest first, rounds going most-played artist first.
pub fn missing_releases(c: &Connection, limit: usize) -> Result<MissingReleases> {
    let mut st = c.prepare(
        "WITH affinity AS (
           SELECT ta.artist_id, SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) + 20 * COUNT(t.loved_at) + COUNT(*) AS w
           FROM track_artists ta JOIN tracks t ON t.id = ta.track_id LEFT JOIN track_stats ts ON ts.track_id = ta.track_id
           GROUP BY ta.artist_id
         ),
         missing AS (
           SELECT ra.*, a.name AS artist_name, COALESCE(f.w, 0) AS w,
                  ROW_NUMBER() OVER (PARTITION BY ra.artist_id ORDER BY
                    CASE ra.album_type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 ELSE 2 END, ra.year IS NULL, ra.year DESC, ra.release_date DESC) AS rn
           FROM remote_albums ra JOIN artists a ON a.id = ra.artist_id LEFT JOIN affinity f ON f.artist_id = ra.artist_id
           WHERE ra.library_album_id IS NULL AND ra.dismissed = 0
             AND (ra.mb_release_group_id IS NULL OR NOT EXISTS (SELECT 1 FROM albums al WHERE al.mb_release_group_id = ra.mb_release_group_id))
         )
         SELECT id, title, album_type, secondary_types, release_date, year, mb_release_group_id, cover_url, track_count, sources,
                artist_id, artist_name
         FROM missing ORDER BY COALESCE(popularity, 0) DESC, rn, w DESC, artist_name LIMIT ?1",
    )?;
    let releases = st
        .query_map(params![limit as i64], |r| {
            let atype: Option<String> = r.get(2)?;
            let secondary: String = r.get(3)?;
            let sources: String = r.get(9)?;
            Ok(MissingRelease {
                artist: ArtistRef { id: Some(r.get(10)?), name: r.get(11)? },
                entry: DiscographyEntry {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    album_type: atype.as_deref().map(parse_album_type),
                    secondary_types: serde_json::from_str(&secondary).unwrap_or_default(),
                    year: r.get(5)?,
                    release_date: r.get(4)?,
                    cover_url: r.get(7)?,
                    mb_release_group_id: r.get(6)?,
                    track_count: r.get(8)?,
                    library_album: None,
                    sources: serde_json::from_str(&sources).unwrap_or_default(),
                    dismissed: false,
                },
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (checked, total): (i64, i64) = c.query_row(
        "SELECT COUNT(a.discography_refreshed_at), COUNT(*) FROM artists a
         WHERE EXISTS (SELECT 1 FROM album_artists aa WHERE aa.artist_id = a.id AND aa.role = 'main')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(MissingReleases { releases, artists_checked: checked as i32, artists_total: total as i32 })
}

/// 1234567 → "1.2M".
fn compact_count(n: i64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.0}K", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// Your artists by affinity (plays + 20 × loved tracks), most first.
fn top_artists(c: &Connection, limit: usize) -> Result<Vec<(String, f32)>> {
    let mut st = c.prepare(
        "SELECT a.name, SUM(COALESCE(ts.play_count, 0) + COALESCE(ts.imported_plays, 0)) + 20 * COUNT(t.loved_at) AS w
         FROM track_artists ta JOIN tracks t ON t.id = ta.track_id JOIN artists a ON a.id = ta.artist_id
         LEFT JOIN track_stats ts ON ts.track_id = ta.track_id
         WHERE ta.role = 'main' GROUP BY ta.artist_id ORDER BY w DESC, COUNT(*) DESC LIMIT ?1",
    )?;
    let rows = st.query_map([limit as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)? as f32)))?;
    let mut out: Vec<(String, f32)> = rows.collect::<std::result::Result<_, _>>()?;
    let n = out.len().max(1) as f32;
    // Affinity 1.0 for the first down to 0.3 for the last, like recommended artists.
    for (i, a) in out.iter_mut().enumerate() {
        a.1 = 1.0 - 0.7 * i as f32 / n;
    }
    Ok(out)
}

/// The two song lists on Discover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongList {
    /// Best-known songs (Last.fm) by your most played artists that you don't have.
    Missing,
    /// A song by each artist new to you.
    New,
}

impl SongList {
    fn key(self) -> &'static str {
        match self {
            SongList::Missing => "discover:missing-songs",
            SongList::New => "discover:new-songs",
        }
    }

    fn running(self) -> &'static std::sync::atomic::AtomicBool {
        static FLAGS: [std::sync::atomic::AtomicBool; 2] = [std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false)];
        &FLAGS[self as usize]
    }
}

/// A Discover song list. Finding the songs takes a while (many lookups), so a list older than
/// a few hours is made again in the background: meanwhile the previous one is returned with
/// `pending`.
pub async fn songs(s: &AppState, list: SongList) -> Result<DiscoverSongs> {
    let blocked = s.db.read(super::blocked::Blocked::load).await?;
    let keep = |songs: Vec<RadioTrack>| songs.into_iter().filter(|t| t.remote.as_ref().is_none_or(|r| !blocked.track(r))).collect();
    if let Some(songs) = s.provider_cache.get::<Vec<RadioTrack>>(&format!("{}:fresh", list.key())).await {
        if songs.is_empty() {
            // The last attempt found nothing: the previous list (if any) until it is tried
            // again (when this entry expires), not a new attempt on every look.
            let last = s.provider_cache.get::<Vec<RadioTrack>>(&format!("{}:last", list.key())).await.unwrap_or_default();
            return Ok(DiscoverSongs { songs: keep(last), pending: false });
        }
        return Ok(DiscoverSongs { songs: keep(songs), pending: false });
    }
    refresh(s, list);
    let songs = s.provider_cache.get::<Vec<RadioTrack>>(&format!("{}:last", list.key())).await.unwrap_or_default();
    Ok(DiscoverSongs { songs: keep(songs), pending: true })
}

/// Make the lists that are older than a few hours again, in the background (hourly maintenance).
pub async fn warm(s: &AppState) {
    for list in [SongList::Missing, SongList::New] {
        // An empty list counts as stale (the lookups failed last time).
        let fresh = s.provider_cache.get::<Vec<RadioTrack>>(&format!("{}:fresh", list.key())).await;
        if fresh.is_none_or(|v| v.is_empty()) {
            refresh(s, list);
        }
    }
}

/// Make the next page of a list in the background, so "Show more" is instant.
fn prefetch(s: &AppState, list: SongList, page: usize) {
    if page > 40 {
        return;
    }
    let s = s.clone();
    tokio::spawn(async move {
        let key = format!("{}:page{page}", list.key());
        if s.provider_cache.get::<Vec<RadioTrack>>(&key).await.is_some() {
            return;
        }
        let s2 = s.clone();
        let _ = s
            .provider_cache
            .get_or_fetch(&key, Some(SONGS_TTL), || async move {
                match list {
                    SongList::Missing => missing_songs_for(&s2, page, BACKGROUND_LOOKUP_TIMEOUT).await,
                    SongList::New => new_songs_for(&s2, page, BACKGROUND_LOOKUP_TIMEOUT).await,
                }
            })
            .await;
    });
}

/// Start making a list unless that is already under way.
fn refresh(s: &AppState, list: SongList) {
    use std::sync::atomic::Ordering;
    if list.running().compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    let s = s.clone();
    tokio::spawn(async move {
        let result = match list {
            SongList::Missing => compute_missing_songs(&s).await,
            SongList::New => compute_new_songs(&s).await,
        };
        match result {
            // Nothing found usually means the lookups failed (a provider down, Last.fm busy):
            // keep the previous list and try again soon instead of keeping an empty one for hours.
            Ok(songs) if songs.is_empty() => {
                s.provider_cache.put(&format!("{}:fresh", list.key()), &Vec::<RadioTrack>::new(), Some(RETRY_EMPTY)).await;
                let integ = s.integrations.get(&s.settings);
                let providers = integ.sources.enabled();
                let similar: i64 = s
                    .db
                    .read(|c| Ok(c.query_row("SELECT COUNT(*) FROM artist_similarity WHERE other_artist_id IS NULL", [], |r| r.get(0))?))
                    .await
                    .unwrap_or(0);
                let why = if providers.iter().all(|p| *p == RemoteProvider::Spotify) {
                    "no streaming provider (YouTube, SoundCloud, Bandcamp) is enabled"
                } else if list == SongList::New && similar == 0 {
                    "no similar artists known yet (Deezer and ListenBrainz fill them in the background)"
                } else {
                    "every lookup failed or timed out (see the provider errors above)"
                };
                tracing::warn!(list = list.key(), lastfm = integ.meta.lastfm.is_some(), similar_artists = similar, reason = why, "no discover songs found; trying again in 15 minutes");
            }
            Ok(songs) => {
                prefetch(&s, list, 1);
                s.provider_cache.put(&format!("{}:fresh", list.key()), &songs, Some(SONGS_TTL)).await;
                s.provider_cache.put(&format!("{}:last", list.key()), &songs, Some(Duration::from_secs(30 * 24 * 3600))).await;
                tracing::info!(list = list.key(), songs = songs.len(), "discover songs ready");
            }
            Err(e) => {
                s.provider_cache.put(&format!("{}:fresh", list.key()), &Vec::<RadioTrack>::new(), Some(RETRY_EMPTY)).await;
                tracing::warn!(list = list.key(), error = %e, "could not find discover songs; trying again in 15 minutes");
            }
        }
        list.running().store(false, Ordering::Release);
    });
}

/// Artists per page of "Missing from your artists → Tracks".
const MISSING_PAGE: usize = 10;

async fn compute_missing_songs(s: &AppState) -> Result<Vec<RadioTrack>> {
    missing_songs_for(s, 0, BACKGROUND_LOOKUP_TIMEOUT).await
}

/// A later page of missing songs ("show more"): the next artists by how much you play them.
pub async fn missing_songs_page(s: &AppState, page: usize) -> Result<DiscoverSongs> {
    let key = format!("discover:missing-songs:page{page}");
    let s2 = s.clone();
    let songs: Vec<RadioTrack> =
        s.provider_cache.get_or_fetch(&key, Some(SONGS_TTL), || async move { missing_songs_for(&s2, page, BACKGROUND_LOOKUP_TIMEOUT).await }).await?;
    prefetch(s, SongList::Missing, page + 1);
    let blocked = s.db.read(super::blocked::Blocked::load).await?;
    Ok(DiscoverSongs { songs: songs.into_iter().filter(|t| t.remote.as_ref().is_none_or(|r| !blocked.track(r))).collect(), pending: false })
}

async fn missing_songs_for(s: &AppState, page: usize, timeout: Duration) -> Result<Vec<RadioTrack>> {
    let artists: Vec<(String, f32)> = s.db.read(move |c| top_artists(c, (page + 1) * MISSING_PAGE)).await?.into_iter().skip(page * MISSING_PAGE).collect();
    let mut out = popular_missing(s, &artists, 3, timeout).await;
    drop_owned(s, &mut out).await?;
    // Most popular first (Last.fm listeners).
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(out)
}

/// Best-known songs (Last.fm top ten) of these artists (name, affinity) that the library
/// doesn't have, up to `per_artist` each, matched to a streamable source by that artist.
/// One of an artist's best-known songs, from Last.fm (when set up) or Deezer.
pub(crate) struct TopSong {
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<i64>,
    /// Listeners (Last.fm) or Deezer's popularity rank: higher is more popular.
    pub popularity: i64,
    pub source: &'static str,
}

/// An artist's best-known songs, most popular first: Last.fm's top tracks when it is set up,
/// else Deezer's (no key needed).
pub(crate) async fn top_songs(s: &AppState, name: &str, n: usize) -> Vec<TopSong> {
    let integ = s.integrations.get(&s.settings);
    if let Some(lastfm) = integ.meta.lastfm.as_ref()
        && let Ok(top) = lastfm.artist_top_tracks(name, n).await
        && !top.is_empty()
    {
        return top
            .into_iter()
            .map(|t| TopSong { title: t.name, artist: t.artist, duration_ms: t.duration_ms, popularity: t.listeners.unwrap_or(0), source: "Last.fm" })
            .collect();
    }
    match integ.meta.deezer.top_tracks(name, n).await {
        Ok(top) => top
            .into_iter()
            .map(|t| TopSong {
                title: t.title,
                artist: if t.artist.name.is_empty() { name.to_string() } else { t.artist.name },
                duration_ms: (t.duration > 0).then_some(t.duration * 1000),
                popularity: t.rank,
                source: "Deezer",
            })
            .collect(),
        Err(_) => vec![],
    }
}

/// Best-known songs of these artists (name, affinity) that the library doesn't have, up to
/// `per_artist` each, matched to a streamable source by that artist.
pub(crate) async fn popular_missing(s: &AppState, artists: &[(String, f32)], per_artist: usize, timeout: Duration) -> Vec<RadioTrack> {
    let sources = s.integrations.get(&s.settings).sources.clone();
    let jobs = artists.iter().cloned().map(|(name, affinity)| {
        let (sources, s) = (sources.clone(), s.clone());
        async move { artist_missing(&s, &sources, &name, affinity, per_artist).await }
    });
    // A slow artist only costs its own songs.
    join_all(jobs.map(|j| tokio::time::timeout(timeout, j))).await.into_iter().flatten().flatten().flatten().collect()
}

/// Songs the library has, by title, for one artist.
async fn owned_titles(s: &AppState, artist: &str, titles: Vec<String>) -> Option<Vec<bool>> {
    let artist = artist.to_string();
    s.db.read(move |c| titles.iter().map(|t| Ok(library_track_by_name(c, &artist, t)?.is_some())).collect::<Result<Vec<_>>>()).await.ok()
}

async fn artist_missing(s: &AppState, sources: &jammie_sources::sources::Sources, name: &str, affinity: f32, per_artist: usize) -> Option<Vec<RadioTrack>> {
    let top = top_songs(s, name, 10).await;
    let have = owned_titles(s, name, top.iter().map(|t| t.title.clone()).collect()).await?;
    // The best-known songs it doesn't have, one more than needed, looked up at once.
    let wanted: Vec<(usize, &TopSong)> = top.iter().enumerate().filter(|(i, _)| !have[*i]).take(per_artist + 1).collect();
    let found = join_all(wanted.iter().map(|(_, t)| {
        let q = TrackQuery { title: t.title.clone(), artist: t.artist.clone(), duration_ms: t.duration_ms, ..Default::default() };
        let sources = sources.clone();
        let name = name.to_string();
        // Uploads of the song by someone else (covers, bootlegs) don't count.
        async move { resolve_track_first(&sources, &q, |r| r.score >= CONFIDENT && r.track.streamable && text::same_artist(&r.track.artist, &name)).await }
    }))
    .await;
    let mut out = Vec::new();
    for ((rank, t), m) in wanted.into_iter().zip(found) {
        if out.len() >= per_artist {
            break;
        }
        let Some(m) = m else { continue };
        let label = match (t.source, t.popularity) {
            ("Last.fm", n) if n > 0 => format!("#{} of {name}'s songs on Last.fm ({} listeners), not in your library", rank + 1, compact_count(n)),
            (src, _) => format!("#{} of {name}'s songs on {src}, not in your library", rank + 1),
        };
        let reason = Reason { feature: "popularity".into(), label, contribution: affinity, value: 1.0 - rank as f32 / 10.0 };
        // Score = popularity: lists sort most popular first.
        out.push(RadioTrack { track: None, remote: Some(m.track), score: t.popularity.max(0) as f32, reasons: vec![reason] });
    }
    Some(out)
}

/// A song by each of the artists new to you (similar to the ones you play, not in the
/// library), matched to a streamable source, with why the artist was suggested.
/// Artists per page of "Songs new to you".
const NEW_PAGE: usize = 12;

async fn compute_new_songs(s: &AppState) -> Result<Vec<RadioTrack>> {
    new_songs_for(s, 0, BACKGROUND_LOOKUP_TIMEOUT).await
}

/// A later page of "Songs new to you": the next recommended artists, one song each.
pub async fn new_songs_page(s: &AppState, page: usize) -> Result<DiscoverSongs> {
    let key = format!("discover:new-songs:page{page}");
    let s2 = s.clone();
    let songs: Vec<RadioTrack> =
        s.provider_cache.get_or_fetch(&key, Some(SONGS_TTL), || async move { new_songs_for(&s2, page, BACKGROUND_LOOKUP_TIMEOUT).await }).await?;
    prefetch(s, SongList::New, page + 1);
    let blocked = s.db.read(super::blocked::Blocked::load).await?;
    Ok(DiscoverSongs { songs: songs.into_iter().filter(|t| t.remote.as_ref().is_none_or(|r| !blocked.track(r))).collect(), pending: false })
}

async fn new_songs_for(s: &AppState, page: usize, timeout: Duration) -> Result<Vec<RadioTrack>> {
    let heard = super::songs::heard_on_lastfm(s).await;
    let extra = if heard.is_empty() { 0 } else { 2 * (page + 1) * NEW_PAGE };
    let artists = s.db.read(move |c| super::similar::recommended(c, (page + 1) * NEW_PAGE + extra)).await?;
    let picks: Vec<(String, f32, String)> = artists
        .into_iter()
        .filter(|a| a.artist.is_none() && !heard.contains(&text::compact_artist_key(&a.name)))
        .skip(page * NEW_PAGE)
        .take(NEW_PAGE)
        .map(|a| {
            let why = a.reasons.first().map(|r| r.label.clone()).unwrap_or_else(|| "Similar to artists you play".into());
            (a.name, a.score.min(1.0), format!("{why}, new to you"))
        })
        .collect();
    let weights = super::preset_weights(RadioPreset::Discovery);
    let seed = time::now_ms() / time::DAY;
    let mut out = super::remote_suggestions(s, &picks, picks.len(), &weights, seed, timeout).await;
    drop_owned(s, &mut out).await?;
    Ok(out)
}

/// Leave out songs the library has after all (matched by provider id or artist + title).
pub(crate) async fn drop_owned(s: &AppState, tracks: &mut Vec<RadioTrack>) -> Result<()> {
    let mut remote: Vec<RemoteTrack> = tracks.iter().filter_map(|t| t.remote.clone()).collect();
    let remote = s
        .db
        .read(move |c| {
            annotate_tracks(c, &mut remote)?;
            Ok(remote)
        })
        .await?;
    let owned: std::collections::HashSet<String> = remote.into_iter().filter(|t| t.library_track_id.is_some()).map(|t| t.id).collect();
    tracks.retain(|t| t.remote.as_ref().is_none_or(|r| !owned.contains(&r.id)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use jammie_core::{ids, time};
    use rusqlite::params;

    #[tokio::test]
    async fn recommended_artists_leave_out_ones_you_have() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let names = s
            .db
            .write(|c| {
                let now = time::now_ms();
                let mut ids_ = vec![];
                for name in ["underscores", "purity://filter"] {
                    let (ar, al, t) = (ids::new_id(), ids::new_id(), ids::new_id());
                    c.execute("INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, ?2, ?2, ?2, ?2, ?3, ?3)", params![ar, name, now])?;
                    c.execute("INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES (?1, 'x', 'x', 'x', ?2, ?3, ?3, ?3)", params![al, name, now])?;
                    c.execute("INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at) VALUES (?1, ?2, 't', 't', 't', ?3, ?1, ?4, ?4, ?4)", params![t, al, name, now])?;
                    c.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![t, ar])?;
                    c.execute("INSERT INTO track_stats (track_id, play_count) VALUES (?1, 5)", [&t])?;
                    ids_.push(ar);
                }
                // A stale row: "Purity Filter" is purity://filter, which the library has.
                for (other, score) in [("Purity Filter", 0.9), ("Jane Remover", 0.8)] {
                    c.execute(
                        "INSERT INTO artist_similarity (artist_id, source, other_name, score, updated_at) VALUES (?1, 'lastfm', ?2, ?3, ?4)",
                        params![ids_[0], other, score, now],
                    )?;
                }
                Ok(crate::reco::similar::recommended(c, 10)?.into_iter().map(|a| a.name).collect::<Vec<_>>())
            })
            .await
            .unwrap();
        assert_eq!(names, vec!["Jane Remover"]);
    }

    #[tokio::test]
    async fn missing_releases_interleave_artists_and_skip_owned_or_dismissed() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::app::build_state(crate::api::metadata::tests::config(dir.path())).await.expect("state");
        let res = s
            .db
            .write(|c| {
                let now = time::now_ms();
                let mut artists = vec![];
                for (name, plays) in [("Loved", 50), ("Rare", 1)] {
                    let (ar, al, t) = (ids::new_id(), ids::new_id(), ids::new_id());
                    c.execute("INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at) VALUES (?1, ?2, ?2, ?2, ?2, ?3, ?3)", params![ar, name, now])?;
                    c.execute("INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, mb_release_group_id, added_at, created_at, updated_at) VALUES (?1, 'Owned', 'owned', 'owned', ?2, ?3, ?4, ?4, ?4)", params![al, name, format!("rg-owned-{name}"), now])?;
                    c.execute("INSERT INTO album_artists (album_id, artist_id) VALUES (?1, ?2)", params![al, ar])?;
                    c.execute("INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, added_at, created_at, updated_at) VALUES (?1, ?2, 't', 't', 't', ?3, ?1, ?4, ?4, ?4)", params![t, al, name, now])?;
                    c.execute("INSERT INTO track_artists (track_id, artist_id) VALUES (?1, ?2)", params![t, ar])?;
                    c.execute("INSERT INTO track_stats (track_id, play_count) VALUES (?1, ?2)", params![t, plays])?;
                    c.execute("UPDATE artists SET discography_refreshed_at = ?2 WHERE id = ?1 AND name = 'Loved'", params![ar, now])?;
                    artists.push(ar);
                }
                let entry = |artist: &str, title: &str, kind: &str, year: i32, rg: &str, dismissed: i64| -> rusqlite::Result<usize> {
                    c.execute(
                        "INSERT INTO remote_albums (id, artist_id, title, album_type, year, mb_release_group_id, dismissed, refreshed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                        params![ids::new_id(), artist, title, kind, year, rg, dismissed],
                    )
                };
                entry(&artists[0], "Loved single", "single", 2024, "rg1", 0)?;
                entry(&artists[0], "Loved album", "album", 2020, "rg2", 0)?;
                entry(&artists[0], "Loved owned", "album", 2019, "rg-owned-Loved", 0)?;
                entry(&artists[0], "Loved dismissed", "album", 2025, "rg3", 1)?;
                entry(&artists[1], "Rare album", "album", 2010, "rg4", 0)?;
                let first = super::missing_releases(c, 10)?;
                // Last.fm play counts put the popular one first.
                crate::enrich::discography::store_popularity(
                    c,
                    &artists[1],
                    &[jammie_metadata::LfmAlbum { name: "Rare Album".into(), mbid: None, playcount: Some(1_000_000) }],
                )?;
                let second = super::missing_releases(c, 10)?;
                Ok((first, second))
            })
            .await
            .unwrap();
        let (res, ranked) = res;
        let titles: Vec<&str> = res.releases.iter().map(|r| r.entry.title.as_str()).collect();
        assert_eq!(titles, vec!["Loved album", "Rare album", "Loved single"]);
        assert_eq!(res.releases[0].artist.name, "Loved");
        assert_eq!((res.artists_checked, res.artists_total), (1, 2));
        let titles: Vec<&str> = ranked.releases.iter().map(|r| r.entry.title.as_str()).collect();
        assert_eq!(titles, vec!["Rare album", "Loved album", "Loved single"], "most popular first");
        assert_eq!(super::compact_count(1_234_567), "1.2M");
    }
}
