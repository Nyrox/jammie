//! Discord Rich Presence: shows what's playing ("Listening to …" with cover art and a progress
//! bar) through the Discord app running on this computer. Off, on, or a chosen song instead
//! (`DiscordMode::Custom`).
//!
//! Discord's IPC is blocking, so a dedicated thread owns the connection; playback updates send
//! it what to show, and it only talks to Discord when that changes.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use discord_rich_presence::activity::{Activity, ActivityType, Assets, StatusDisplayType, Timestamps};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};
use jammie_api::*;
use jammie_core::time;

use crate::state::AppState;

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    app_id: String,
    title: String,
    artist: String,
    album: Option<String>,
    image: Option<String>,
    /// Unix ms the song (as shown) started, and ends.
    start_ms: i64,
    end_ms: Option<i64>,
}

static TX: OnceLock<Sender<Option<Shown>>> = OnceLock::new();
/// The latest playback state, to re-show it when the settings change.
static LAST: Mutex<Option<PlaybackState>> = Mutex::new(None);

fn sender() -> &'static Sender<Option<Shown>> {
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().name("discord".into()).spawn(move || worker(rx)).expect("discord thread");
        tx
    })
}

/// A device's playback changed.
pub fn on_state(s: &AppState, ps: &PlaybackState) {
    *LAST.lock().unwrap() = Some(ps.clone());
    refresh(s);
}

/// Show (or clear) the presence for the latest playback state and current settings.
pub fn refresh(s: &AppState) {
    let cfg = s.settings.get().integrations;
    let mode = cfg.discord_mode.unwrap_or(DiscordMode::Off);
    if mode == DiscordMode::Off || cfg.discord_app_id.is_none() {
        // Nothing to clear if it never started.
        if let Some(tx) = TX.get() {
            let _ = tx.send(None);
        }
        return;
    }
    let ps = LAST.lock().unwrap().clone();
    let s = s.clone();
    tokio::spawn(async move {
        let shown = match ps {
            Some(ps) if ps.playing => shown_for(&s, &ps, mode, cfg.discord_app_id.unwrap_or_default(), cfg.discord_custom).await,
            _ => None,
        };
        tracing::debug!(shown = ?shown.as_ref().map(|x| &x.title), "discord: update");
        let _ = sender().send(shown);
    });
}

async fn shown_for(s: &AppState, ps: &PlaybackState, mode: DiscordMode, app_id: String, custom: Option<DiscordSong>) -> Option<Shown> {
    let now = time::now_ms();
    let pos = ps.position_ms.max(0);
    // The reported position was true at `updated_at`.
    let elapsed = pos + if ps.playing { (now - ps.updated_at).clamp(0, 5_000) } else { 0 };
    let (title, artist, album, image, duration) = if mode == DiscordMode::Custom {
        let c = custom?;
        (c.title, c.artist, c.album, c.image_url, c.duration_ms)
    } else {
        let e = ps.queue.get(ps.index.max(0) as usize)?;
        if let Some(r) = &e.remote {
            (r.title.clone(), r.artist.clone(), r.album.clone(), r.artwork_url.clone(), r.duration_ms)
        } else {
            let id = e.track_id.clone()?;
            let tid = id.clone();
            let t = s.db.read(move |c| crate::library::summary::track_summaries(c, &[id])).await.ok()?.pop()?;
            // The album's own cover: a temporary link to it in the bucket when that's short
            // enough for Discord, else Cover Art Archive's for its MusicBrainz release.
            let mut cover = match &t.cover {
                Some(hash) => cover_link(s, hash).await.filter(|u| u.len() <= MAX_URL),
                None => None,
            };
            if cover.is_none() {
                let mbid: Option<String> = s
                    .db
                    .read(move |c| {
                        Ok(c.query_row("SELECT a.mb_release_id FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.id = ?1", [tid], |r| r.get(0))?)
                    })
                    .await
                    .ok()
                    .flatten();
                if let Some(m) = mbid {
                    cover = caa_front(&m).await;
                }
            }
            (t.title, t.artist_credit, Some(t.album_title), cover, t.duration_ms)
        }
    };
    // Discord needs a public image: else look the album up on Deezer.
    let image = match image {
        Some(u) if u.starts_with("https://") && u.len() <= MAX_URL => Some(u),
        _ => match &album {
            Some(a) => s.integrations.get(&s.settings).meta.deezer.album_cover(&artist, a).await.ok().flatten(),
            None => None,
        },
    };
    // A chosen song loops through its length while you listen.
    let into = match duration {
        Some(d) if d > 0 && mode == DiscordMode::Custom => elapsed % d,
        _ => elapsed,
    };
    let start_ms = now - into;
    Some(Shown { app_id, title, artist, album, image, start_ms, end_ms: duration.filter(|d| *d > 0).map(|d| start_ms + d) })
}

/// Discord drops the whole activity when an image URL is longer than this.
const MAX_URL: usize = 300;

/// Cover Art Archive's front cover of a release, if it has one (checked once per release).
async fn caa_front(mbid: &str) -> Option<String> {
    static KNOWN: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
    let url = format!("https://coverartarchive.org/release/{mbid}/front-500");
    if let Some((_, ok)) = KNOWN.lock().unwrap().iter().find(|(m, _)| m == mbid) {
        return ok.then_some(url);
    }
    let ok = reqwest::Client::new()
        .head(&url)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success() || r.status().is_redirection());
    KNOWN.lock().unwrap().push((mbid.to_string(), ok));
    ok.then_some(url)
}

/// A presigned link to a stored cover, reused for 6 hours (valid 12) so Discord isn't sent a
/// new URL on every playback update. None without S3.
async fn cover_link(s: &AppState, hash: &str) -> Option<String> {
    static LINKS: Mutex<Vec<(String, String, i64)>> = Mutex::new(Vec::new());
    let now = time::now_ms();
    if let Some((_, url, _)) = LINKS.lock().unwrap().iter().find(|(h, _, at)| h == hash && now - at < 6 * time::HOUR) {
        return Some(url.clone());
    }
    let url = s.storage.presign(&crate::storage::Storage::art_key(hash), Duration::from_secs(12 * 3600)).await?;
    let mut links = LINKS.lock().unwrap();
    links.retain(|(h, _, at)| h != hash && now - at < 6 * time::HOUR);
    links.push((hash.to_string(), url.clone(), now));
    Some(url)
}

fn worker(rx: Receiver<Option<Shown>>) {
    let mut client: Option<(String, DiscordIpcClient)> = None;
    let mut want: Option<Shown> = None;
    let mut shown: Option<Shown> = None;
    let mut warned = false;
    loop {
        // Retry now and then while Discord isn't running.
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(next) => {
                // Drain: only the latest matters.
                let mut next = next;
                while let Ok(n) = rx.try_recv() {
                    next = n;
                }
                want = next;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if same(&want, &shown) {
            continue;
        }
        let Some(w) = want.clone() else {
            if let Some((_, c)) = client.as_mut() {
                let _ = c.clear_activity();
            }
            shown = None;
            continue;
        };
        if client.as_ref().is_none_or(|(id, _)| *id != w.app_id) {
            if let Some((_, mut c)) = client.take() {
                let _ = c.close();
            }
            let mut c = DiscordIpcClient::new(&w.app_id);
            if let Err(e) = c.connect() {
                // Said once per outage: a server without Discord nearby retries every 20 s.
                if !warned {
                    tracing::warn!(error = %e, "discord: not connected (is the Discord app running on this computer?)");
                    warned = true;
                }
                continue; // Discord isn't running; try again later.
            }
            warned = false;
            tracing::info!("discord: connected");
            client = Some((w.app_id.clone(), c));
        }
        let (_, c) = client.as_mut().expect("connected");
        let mut assets = Assets::new();
        if let Some(img) = &w.image {
            assets = assets.large_image(img.as_str());
        }
        if let Some(a) = &w.album {
            assets = assets.large_text(a.as_str());
        }
        let mut ts = Timestamps::new().start(w.start_ms);
        if let Some(end) = w.end_ms {
            ts = ts.end(end);
        }
        let activity = Activity::new()
            .activity_type(ActivityType::Listening)
            .status_display_type(StatusDisplayType::Details)
            .details(pad(&w.title))
            .state(pad(&w.artist))
            .assets(assets)
            .timestamps(ts);
        match c.set_activity(activity) {
            Ok(()) => {
                tracing::info!(title = %w.title, "discord: showing");
                shown = Some(w);
            }
            Err(e) => {
                tracing::warn!(error = %e, "discord: couldn't set the activity");
                // Discord closed: reconnect on the next try.
                client = None;
                shown = None;
            }
        }
    }
}

/// The same song at (about) the same position: no need to tell Discord again. Discord allows
/// only a few updates a minute.
fn same(a: &Option<Shown>, b: &Option<Shown>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.app_id == b.app_id && a.title == b.title && a.artist == b.artist && a.image == b.image && (a.start_ms - b.start_ms).abs() < 3_000
        }
        _ => false,
    }
}

/// Discord wants 2–128 characters.
fn pad(s: &str) -> String {
    let mut t: String = s.chars().take(128).collect();
    while t.chars().count() < 2 {
        t.push(' ');
    }
    t
}
