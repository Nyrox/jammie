//! Last.fm: scrobbling, "now playing" and two-way loved-track sync.
//!
//! - Plays are scrobbled by the `lastfm.scrobble` job (queued shortly after plays are reported
//!   and hourly as a backlog sweep). Last.fm's rules apply: tracks longer than 30 s, played for
//!   half their length or 4 minutes. Plays that can never be scrobbled (too short, imported,
//!   older than 14 days, no metadata) are marked with `scrobbled_at = 0`.
//! - Local love/unlove actions go through `lastfm_outbox` (`lastfm.outbox` job) so they survive
//!   outages; `lastfm.sync_loved` reconciles both sides against the snapshot taken at the last
//!   sync (`lastfm_loved_snapshot`), which tells "unloved on one side" apart from "loved on the
//!   other side since".

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use jammie_api::{EntityType, RemoteTrack};
use jammie_core::db::util::{get_setting, set_setting};
use jammie_core::{Error, Result, text, time};
use jammie_metadata::{LastFm, Scrobble};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::jobs::{Class, EnqueueOpts, JobCtx, JobSpec};
use crate::library::credits;
use crate::state::AppState;

/// Last.fm rejects scrobbles older than this.
const MAX_AGE: i64 = 14 * time::DAY;
const MIN_TRACK_MS: i64 = 30_000;
const FOUR_MINUTES: i64 = 240_000;
const OUTBOX_MAX_ATTEMPTS: i64 = 5;
const SYNCED_AT_KEY: &str = "lastfm.loved_synced_at";

pub fn job_specs() -> Vec<JobSpec> {
    vec![
        crate::job_spec!("lastfm.scrobble", Class::General, 5, job_scrobble),
        crate::job_spec!("lastfm.outbox", Class::General, 5, job_outbox),
        crate::job_spec!("lastfm.sync_loved", Class::General, 3, job_sync_loved),
        // Searches providers track by track; the downloads themselves are separate jobs.
        crate::job_spec!("lastfm.import_top", Class::Enrich, 3, job_import_top),
    ]
}

/// Connected Last.fm client + session key + username, if scrobbling/sync is possible at all.
fn connected(s: &AppState) -> Option<(std::sync::Arc<crate::integrations::Integrations>, String, String)> {
    let integ = s.integrations.get(&s.settings);
    let (key, user) = integ.lastfm_session(&s.settings)?;
    if !integ.meta.lastfm.as_ref()?.can_authenticate() {
        return None;
    }
    Some((integ, key, user))
}

/// Errors that should stop a Last.fm job (and retry later, or surface a broken session) rather
/// than being attributed to one item.
fn fatal(e: &Error) -> bool {
    e.is_transient() || matches!(e, Error::Unauthorized(_) | Error::NotConfigured(_))
}

fn client(integ: &crate::integrations::Integrations) -> Result<&LastFm> {
    integ.meta.lastfm.as_ref().ok_or_else(|| Error::NotConfigured("Last.fm".into()))
}

// ---------------------------------------------------------------- scrobbling

/// Last.fm's scrobble rule: the track is longer than 30 s and was played for at least half its
/// duration or 4 minutes. Without a known duration, a completed play of > 30 s or 4 minutes of
/// listening counts.
pub fn eligible(ms_played: i64, duration_ms: Option<i64>, completed: bool) -> bool {
    match duration_ms.filter(|d| *d > 0) {
        Some(d) => d > MIN_TRACK_MS && (completed || ms_played >= (d / 2).min(FOUR_MINUTES)),
        None => ms_played >= FOUR_MINUTES || (completed && ms_played > MIN_TRACK_MS),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackMeta {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<i32>,
    pub mbid: Option<String>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct PendingPlay {
    pub id: String,
    pub started_at: i64,
    pub ms_played: i64,
    pub duration_ms: Option<i64>,
    pub completed: bool,
    pub imported: bool,
    pub meta: Option<TrackMeta>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Scrobble(Scrobble),
    /// Never scrobbleable: mark it so it isn't looked at again.
    Never,
    /// Not yet (timestamp in the future, e.g. a client clock ahead).
    Later,
}

pub fn verdict(p: &PendingPlay, now: i64) -> Verdict {
    let Some(m) = &p.meta else { return Verdict::Never };
    if p.imported || m.artist.trim().is_empty() || m.title.trim().is_empty() || p.started_at < now - MAX_AGE {
        return Verdict::Never;
    }
    if p.started_at > now {
        return Verdict::Later;
    }
    let duration = p.duration_ms.filter(|d| *d > 0).or(m.duration_ms);
    if !eligible(p.ms_played, duration, p.completed) {
        return Verdict::Never;
    }
    Verdict::Scrobble(Scrobble {
        artist: m.artist.clone(),
        track: m.title.clone(),
        album: m.album.clone(),
        album_artist: m.album_artist.clone(),
        timestamp_secs: p.started_at / 1000,
        duration_secs: duration.map(|d| d / 1000),
        track_number: m.track_number,
        mbid: m.mbid.clone(),
    })
}

/// Scrobble metadata of a library track: the main artist (as Last.fm expects), album and
/// album artist.
pub fn track_meta(c: &Connection, track_id: &str) -> Result<Option<TrackMeta>> {
    let row: Option<(String, Option<i32>, Option<String>, Option<i64>, String, String)> = c
        .query_row(
            "SELECT t.title, t.track_number, t.mb_recording_id, t.duration_ms, al.title, al.artist_credit
             FROM tracks t JOIN albums al ON al.id = t.album_id WHERE t.id = ?1",
            [track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?;
    let Some((title, number, mbid, duration, album, album_artist)) = row else { return Ok(None) };
    let cr = credits::load(c, "track_artists", "track_id", track_id)?;
    let artist = if cr.is_empty() { album_artist.clone() } else { credits::main_name(&cr).to_string() };
    Ok(Some(TrackMeta {
        artist,
        title,
        album: Some(album).filter(|a| !a.trim().is_empty()),
        album_artist: Some(album_artist).filter(|a| !a.trim().is_empty()),
        track_number: number,
        mbid,
        duration_ms: duration,
    }))
}

fn remote_meta(raw: &str) -> Option<TrackMeta> {
    let t: RemoteTrack = serde_json::from_str(raw).ok()?;
    let artist = t.artists.first().cloned().filter(|a| !a.trim().is_empty()).unwrap_or(t.artist.clone());
    Some(TrackMeta {
        artist: artist.trim_end_matches(" - Topic").to_string(),
        title: t.title,
        album: t.album,
        album_artist: None,
        track_number: t.track_number,
        mbid: None,
        duration_ms: t.duration_ms,
    })
}

pub fn load_pending(c: &Connection, limit: usize) -> Result<Vec<PendingPlay>> {
    let mut st = c.prepare(
        "SELECT id, started_at, ms_played, duration_ms, completed, imported_from IS NOT NULL, track_id, remote
         FROM plays WHERE scrobbled_at IS NULL ORDER BY started_at LIMIT ?1",
    )?;
    let rows: Vec<(PendingPlay, Option<String>, Option<String>)> = st
        .query_map([limit as i64], |r| {
            Ok((
                PendingPlay {
                    id: r.get(0)?,
                    started_at: r.get(1)?,
                    ms_played: r.get(2)?,
                    duration_ms: r.get(3)?,
                    completed: r.get::<_, i64>(4)? != 0,
                    imported: r.get(5)?,
                    meta: None,
                },
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (mut p, track_id, remote) in rows {
        p.meta = match (track_id, remote) {
            (Some(t), _) => track_meta(c, &t)?,
            (None, Some(r)) => remote_meta(&r),
            _ => None,
        };
        out.push(p);
    }
    Ok(out)
}

fn mark_scrobbled(c: &Connection, ids: &[String], at: i64) -> Result<()> {
    let mut st = c.prepare_cached("UPDATE plays SET scrobbled_at = ?1 WHERE id = ?2 AND scrobbled_at IS NULL")?;
    for id in ids {
        st.execute(params![at, id])?;
    }
    Ok(())
}

/// Plays were reported: scrobble them shortly (coalesced with other reports).
pub async fn on_plays_recorded(s: &AppState) {
    if !s.settings.get().integrations.lastfm_scrobble || connected(s).is_none() {
        return;
    }
    enqueue_scrobble(s, Some(Duration::from_secs(30))).await;
}

async fn enqueue_scrobble(s: &AppState, delay: Option<Duration>) {
    let r = s
        .jobs
        .enqueue("lastfm.scrobble", "Scrobble to Last.fm", json!({}), EnqueueOpts { dedupe_key: Some("lastfm.scrobble".into()), delay, ..Default::default() })
        .await;
    if let Err(e) = r {
        tracing::warn!(error = %e, "could not queue scrobbling");
    }
}

/// Tell Last.fm what's playing. Fire-and-forget: never blocks, never errors.
pub async fn now_playing(s: &AppState, track_id: &str) {
    if !s.settings.get().integrations.lastfm_scrobble {
        return;
    }
    let Some((integ, sk, _)) = connected(s) else { return };
    let (s, track_id) = (s.clone(), track_id.to_string());
    tokio::spawn(async move {
        let meta = match s.db.read(move |c| track_meta(c, &track_id)).await {
            Ok(Some(m)) => m,
            _ => return,
        };
        let Ok(lfm) = client(&integ) else { return };
        let sc = Scrobble {
            artist: meta.artist,
            track: meta.title,
            album: meta.album,
            album_artist: meta.album_artist,
            timestamp_secs: time::now_ms() / 1000,
            duration_secs: meta.duration_ms.map(|d| d / 1000),
            track_number: meta.track_number,
            mbid: meta.mbid,
        };
        if let Err(e) = lfm.now_playing(&sk, &sc).await {
            tracing::debug!(error = %e, "last.fm now playing failed");
        }
    });
}

/// `lastfm.scrobble` job: submit every pending eligible play, oldest first, 50 per request.
pub async fn job_scrobble(ctx: JobCtx) -> Result<Option<Value>> {
    let s = ctx.state.clone();
    if !s.settings.get().integrations.lastfm_scrobble {
        return Ok(Some(json!({ "skipped": "scrobbling is disabled" })));
    }
    let Some((integ, sk, _)) = connected(&s) else {
        return Ok(Some(json!({ "skipped": "Last.fm is not connected" })));
    };
    let lfm = client(&integ)?;
    let (mut sent, mut never) = (0usize, 0usize);
    loop {
        ctx.check()?;
        let batch = s.db.read(|c| load_pending(c, 200)).await?;
        let full = batch.len() == 200;
        let now = time::now_ms();
        let mut skip_ids = Vec::new();
        let mut todo: Vec<(String, Scrobble)> = Vec::new();
        let mut later = 0;
        for p in &batch {
            match verdict(p, now) {
                Verdict::Scrobble(sc) => todo.push((p.id.clone(), sc)),
                Verdict::Never => skip_ids.push(p.id.clone()),
                Verdict::Later => later += 1,
            }
        }
        never += skip_ids.len();
        if !skip_ids.is_empty() {
            s.db.write(move |tx| mark_scrobbled(tx, &skip_ids, 0)).await?;
        }
        for chunk in todo.chunks(50) {
            ctx.check()?;
            let items: Vec<Scrobble> = chunk.iter().map(|(_, sc)| sc.clone()).collect();
            let (mut ok_ids, mut bad_ids) = (Vec::new(), Vec::new());
            match lfm.scrobble(&sk, &items).await {
                Ok(()) => ok_ids.extend(chunk.iter().map(|(id, _)| id.clone())),
                Err(e) if fatal(&e) => return Err(e),
                // Last.fm rejected the batch: find the offending play(s) one by one so a single
                // bad entry can't block the queue forever.
                Err(e) => {
                    tracing::info!(error = %e, "last.fm rejected a scrobble batch; retrying individually");
                    for (id, sc) in chunk {
                        match lfm.scrobble(&sk, std::slice::from_ref(sc)).await {
                            Ok(()) => ok_ids.push(id.clone()),
                            Err(e) if fatal(&e) => return Err(e),
                            Err(_) => bad_ids.push(id.clone()),
                        }
                    }
                }
            }
            sent += ok_ids.len();
            never += bad_ids.len();
            s.db
                .write(move |tx| {
                    mark_scrobbled(tx, &ok_ids, time::now_ms())?;
                    mark_scrobbled(tx, &bad_ids, 0)
                })
                .await?;
            ctx.progress(0.5, format!("{sent} scrobbled")).await;
        }
        // Only plays waiting for their timestamp are left: they'll be picked up later.
        if !full || later == batch.len() {
            break;
        }
    }
    Ok(Some(json!({ "scrobbled": sent, "skipped": never })))
}

// ---------------------------------------------------------------- loved tracks

pub type LoveKey = (String, String);

/// Matching key for a loved track across services: main artist + cleaned title.
pub fn love_key(artist: &str, title: &str) -> LoveKey {
    (text::artist_key(artist), text::match_key(&text::clean_title(title)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Loved {
    pub artist: String,
    pub title: String,
    pub loved_at: Option<i64>,
}

impl Loved {
    pub fn key(&self) -> LoveKey {
        love_key(&self.artist, &self.title)
    }
}

/// What a two-way sync should do.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Plan {
    /// Loved on Last.fm since the last sync → love locally.
    pub love_local: Vec<Loved>,
    /// Unloved on Last.fm since the last sync → unlove locally.
    pub unlove_local: Vec<Loved>,
    /// Loved locally, unknown to Last.fm → love there.
    pub push_love: Vec<Loved>,
    /// Unloved locally since the last sync → unlove there.
    pub push_unlove: Vec<Loved>,
}

fn by_key(items: &[Loved]) -> HashMap<LoveKey, &Loved> {
    let mut m: HashMap<LoveKey, &Loved> = HashMap::new();
    for it in items {
        let k = it.key();
        if k.0.is_empty() || k.1.is_empty() {
            continue;
        }
        // Keep the most recent love of duplicates (same song on several albums).
        match m.get(&k) {
            Some(prev) if prev.loved_at >= it.loved_at => {}
            _ => {
                m.insert(k, it);
            }
        }
    }
    m
}

/// Three-way reconciliation of remote (Last.fm), snapshot (both sides at the last sync) and
/// local loved tracks. Keys with a pending outbox action are left alone (local intent wins and
/// is still being delivered).
pub fn reconcile(remote: &[Loved], snapshot: &[Loved], local: &[Loved], pending: &HashSet<LoveKey>, last_sync: Option<i64>) -> Plan {
    let (r, s, l) = (by_key(remote), by_key(snapshot), by_key(local));
    let mut plan = Plan::default();
    let mut keys: Vec<&LoveKey> = r.keys().chain(s.keys()).chain(l.keys()).collect::<HashSet<_>>().into_iter().collect();
    keys.sort();
    for k in keys {
        if pending.contains(k) {
            continue;
        }
        match (r.get(k), s.get(k), l.get(k)) {
            // Loved remotely, not locally.
            (Some(rv), None, None) => plan.love_local.push((*rv).clone()),
            (Some(rv), Some(_), None) => plan.push_unlove.push((*rv).clone()),
            // Unloved remotely since the last sync.
            (None, Some(_), Some(lv)) => {
                if lv.loved_at.zip(last_sync).is_some_and(|(at, sync)| at > sync) {
                    // ...but re-loved locally after that sync: local wins.
                    plan.push_love.push((*lv).clone());
                } else {
                    plan.unlove_local.push((*lv).clone());
                }
            }
            // Loved locally, Last.fm never had it.
            (None, None, Some(lv)) => plan.push_love.push((*lv).clone()),
            _ => {}
        }
    }
    plan
}

/// Local loved tracks (main artist + title + loved_at).
fn local_loved(c: &Connection) -> Result<Vec<(String, Loved)>> {
    let mut st = c.prepare("SELECT id, title, loved_at FROM tracks WHERE loved_at IS NOT NULL")?;
    let rows: Vec<(String, String, Option<i64>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, title, loved_at) in rows {
        let cr = credits::load(c, "track_artists", "track_id", &id)?;
        let artist = if cr.is_empty() {
            c.query_row("SELECT artist_credit FROM tracks WHERE id = ?1", [&id], |r| r.get::<_, String>(0))?
        } else {
            credits::main_name(&cr).to_string()
        };
        out.push((id, Loved { artist, title, loved_at }));
    }
    Ok(out)
}

fn load_snapshot(c: &Connection) -> Result<Vec<Loved>> {
    let mut st = c.prepare("SELECT artist, title, loved_at FROM lastfm_loved_snapshot")?;
    Ok(st
        .query_map([], |r| Ok(Loved { artist: r.get(0)?, title: r.get(1)?, loved_at: r.get(2)? }))?
        .collect::<std::result::Result<_, _>>()?)
}

fn snapshot_put(c: &Connection, l: &Loved) -> Result<()> {
    let (ak, tk) = l.key();
    c.execute(
        "INSERT OR REPLACE INTO lastfm_loved_snapshot (artist_key, title_key, artist, title, loved_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![ak, tk, l.artist, l.title, l.loved_at],
    )?;
    Ok(())
}

fn snapshot_remove(c: &Connection, l: &Loved) -> Result<()> {
    let (ak, tk) = l.key();
    c.execute("DELETE FROM lastfm_loved_snapshot WHERE artist_key = ?1 AND title_key = ?2", params![ak, tk])?;
    Ok(())
}

/// Library tracks matching a love key (prefix scan on `title_fold`, exact key check in Rust).
fn tracks_for_key(c: &Connection, l: &Loved) -> Result<Vec<(String, Option<i64>)>> {
    let key = l.key();
    let prefix = key.1.clone();
    let mut st = c.prepare(
        "SELECT id, title, loved_at, artist_credit FROM tracks WHERE title_fold >= ?1 AND title_fold < ?1 || char(1114111)
         ORDER BY is_bonus, added_at LIMIT 200",
    )?;
    let rows: Vec<(String, String, Option<i64>, String)> =
        st.query_map([&prefix], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::new();
    for (id, title, loved_at, credit) in rows {
        if text::match_key(&text::clean_title(&title)) != key.1 {
            continue;
        }
        let cr = credits::load(c, "track_artists", "track_id", &id)?;
        let artist = if cr.is_empty() { credit } else { credits::main_name(&cr).to_string() };
        if text::artist_key(&artist) == key.0 {
            out.push((id, loved_at));
        }
    }
    Ok(out)
}

/// Apply remote changes locally. Returns (loved, unloved, not in library).
fn apply_local(c: &Connection, plan: &Plan) -> Result<(usize, usize, usize)> {
    let (mut loved, mut unloved, mut missing) = (0, 0, 0);
    for l in &plan.love_local {
        let tracks = tracks_for_key(c, l)?;
        match tracks.first() {
            Some((id, _)) => {
                if crate::library::edit::set_loved(c, EntityType::Track, id, true)? {
                    if let Some(at) = l.loved_at {
                        c.execute("UPDATE tracks SET loved_at = ?1 WHERE id = ?2", params![at, id])?;
                    }
                    loved += 1;
                }
            }
            None => missing += 1,
        }
    }
    for l in &plan.unlove_local {
        for (id, at) in tracks_for_key(c, l)? {
            if at.is_some() && crate::library::edit::set_loved(c, EntityType::Track, &id, false)? {
                unloved += 1;
            }
        }
    }
    Ok((loved, unloved, missing))
}

/// A track's loved flag changed locally: queue the love/unlove for Last.fm.
pub async fn on_loved_changed(s: &AppState, track_id: &str, loved: bool) {
    if !s.settings.get().integrations.lastfm_sync_loved || connected(s).is_none() {
        return;
    }
    let tid = track_id.to_string();
    let res = s
        .db
        .write(move |tx| {
            let Some(m) = track_meta(tx, &tid)? else { return Ok(false) };
            let action = if loved { "love" } else { "unlove" };
            // Latest intent wins: drop queued actions for the same track.
            let key = love_key(&m.artist, &m.title);
            let mut st = tx.prepare("SELECT id, artist, title FROM lastfm_outbox")?;
            let queued: Vec<(i64, String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
            for (id, a, t) in queued {
                if love_key(&a, &t) == key {
                    tx.execute("DELETE FROM lastfm_outbox WHERE id = ?1", [id])?;
                }
            }
            tx.execute(
                "INSERT INTO lastfm_outbox (action, artist, title, created_at, attempts) VALUES (?1, ?2, ?3, ?4, 0)",
                params![action, m.artist, m.title, time::now_ms()],
            )?;
            Ok(true)
        })
        .await;
    match res {
        Ok(true) => {
            let r = s
                .jobs
                .enqueue("lastfm.outbox", "Send loved tracks to Last.fm", json!({}), EnqueueOpts {
                    dedupe_key: Some("lastfm.outbox".into()),
                    delay: Some(Duration::from_secs(5)),
                    ..Default::default()
                })
                .await;
            if let Err(e) = r {
                tracing::warn!(error = %e, "could not queue Last.fm love");
            }
        }
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %e, "could not record Last.fm love"),
    }
}

#[derive(Debug, Default)]
struct OutboxResult {
    sent: usize,
    dropped: usize,
}

/// Deliver queued love/unlove actions; successful ones update the snapshot. Stops at the first
/// transient failure (returned as the error so the job retries later).
async fn push_outbox(s: &AppState, lfm: &LastFm, sk: &str) -> Result<OutboxResult> {
    let rows: Vec<(i64, String, String, String, i64)> = s
        .db
        .read(|c| {
            let mut st = c.prepare("SELECT id, action, artist, title, attempts FROM lastfm_outbox ORDER BY id")?;
            Ok(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await?;
    let mut res = OutboxResult::default();
    for (id, action, artist, title, attempts) in rows {
        let r = if action == "love" { lfm.love(sk, &artist, &title).await } else { lfm.unlove(sk, &artist, &title).await };
        match r {
            Ok(()) => {
                let item = Loved { artist, title, loved_at: Some(time::now_ms()) };
                let love = action == "love";
                s.db
                    .write(move |tx| {
                        tx.execute("DELETE FROM lastfm_outbox WHERE id = ?1", [id])?;
                        if love { snapshot_put(tx, &item) } else { snapshot_remove(tx, &item) }
                    })
                    .await?;
                res.sent += 1;
            }
            Err(e) => {
                let drop = attempts + 1 >= OUTBOX_MAX_ATTEMPTS || matches!(e, Error::NotFound(_) | Error::Invalid(_));
                s.db
                    .write(move |tx| {
                        if drop {
                            tx.execute("DELETE FROM lastfm_outbox WHERE id = ?1", [id])?;
                        } else {
                            tx.execute("UPDATE lastfm_outbox SET attempts = attempts + 1 WHERE id = ?1", [id])?;
                        }
                        Ok(())
                    })
                    .await?;
                if drop {
                    res.dropped += 1;
                }
                if fatal(&e) {
                    return Err(e);
                }
            }
        }
    }
    Ok(res)
}

/// `lastfm.outbox` job.
pub async fn job_outbox(ctx: JobCtx) -> Result<Option<Value>> {
    let s = ctx.state.clone();
    if !s.settings.get().integrations.lastfm_sync_loved {
        return Ok(Some(json!({ "skipped": "loved-track sync is disabled" })));
    }
    let Some((integ, sk, _)) = connected(&s) else {
        return Ok(Some(json!({ "skipped": "Last.fm is not connected" })));
    };
    let r = push_outbox(&s, client(&integ)?, &sk).await?;
    Ok(Some(json!({ "sent": r.sent, "dropped": r.dropped })))
}

/// `lastfm.sync_loved` job: two-way loved-track sync.
pub async fn job_sync_loved(ctx: JobCtx) -> Result<Option<Value>> {
    let s = ctx.state.clone();
    if !s.settings.get().integrations.lastfm_sync_loved {
        return Ok(Some(json!({ "skipped": "loved-track sync is disabled" })));
    }
    let Some((integ, sk, user)) = connected(&s) else {
        return Ok(Some(json!({ "skipped": "Last.fm is not connected" })));
    };
    let lfm = client(&integ)?;
    ctx.progress(0.05, "Sending pending changes").await;
    let outbox = push_outbox(&s, lfm, &sk).await?;
    ctx.check()?;

    ctx.progress(0.2, "Fetching loved tracks from Last.fm").await;
    let sync_started = time::now_ms();
    let remote: Vec<Loved> = lfm
        .loved_tracks(&user)
        .await?
        .into_iter()
        .map(|l| Loved { artist: l.artist, title: l.title, loved_at: l.loved_at_ms })
        .collect();
    ctx.check()?;

    let (snapshot, local, pending, last_sync) = s
        .db
        .read(|c| {
            let snapshot = load_snapshot(c)?;
            let local: Vec<Loved> = local_loved(c)?.into_iter().map(|(_, l)| l).collect();
            let mut st = c.prepare("SELECT artist, title FROM lastfm_outbox")?;
            let pending: HashSet<LoveKey> = st
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<std::result::Result<Vec<_>, _>>()?
                .into_iter()
                .map(|(a, t)| love_key(&a, &t))
                .collect();
            let last: Option<i64> = get_setting(c, SYNCED_AT_KEY)?;
            Ok((snapshot, local, pending, last))
        })
        .await?;
    let plan = reconcile(&remote, &snapshot, &local, &pending, last_sync);

    ctx.progress(0.5, "Updating local loved tracks").await;
    let plan2 = plan.clone();
    let (loved, unloved, missing) = s.db.write(move |tx| apply_local(tx, &plan2)).await?;

    ctx.progress(0.7, "Updating Last.fm").await;
    let mut pushed_love: Vec<Loved> = Vec::new();
    let mut pushed_unlove: Vec<Loved> = Vec::new();
    let mut errors = 0;
    for l in &plan.push_love {
        ctx.check()?;
        match lfm.love(&sk, &l.artist, &l.title).await {
            Ok(()) => pushed_love.push(l.clone()),
            Err(e) if fatal(&e) => return Err(e),
            Err(e) => {
                tracing::info!(error = %e, artist = %l.artist, title = %l.title, "last.fm love failed");
                errors += 1;
            }
        }
    }
    for l in &plan.push_unlove {
        ctx.check()?;
        match lfm.unlove(&sk, &l.artist, &l.title).await {
            Ok(()) => pushed_unlove.push(l.clone()),
            Err(e) if fatal(&e) => return Err(e),
            Err(e) => {
                tracing::info!(error = %e, artist = %l.artist, title = %l.title, "last.fm unlove failed");
                errors += 1;
            }
        }
    }

    // New snapshot: what Last.fm has now = remote + confirmed loves − confirmed unloves.
    let (n_love, n_unlove) = (pushed_love.len(), pushed_unlove.len());
    s.db
        .write(move |tx| {
            tx.execute("DELETE FROM lastfm_loved_snapshot", [])?;
            let unloved: HashSet<LoveKey> = pushed_unlove.iter().map(Loved::key).collect();
            for l in remote.iter().chain(pushed_love.iter()) {
                if !unloved.contains(&l.key()) {
                    snapshot_put(tx, l)?;
                }
            }
            set_setting(tx, SYNCED_AT_KEY, &sync_started)?;
            Ok(())
        })
        .await?;
    Ok(Some(json!({
        "outbox_sent": outbox.sent,
        "loved_locally": loved,
        "unloved_locally": unloved,
        "not_in_library": missing,
        "loved_on_lastfm": n_love,
        "unloved_on_lastfm": n_unlove,
        "errors": errors,
    })))
}

/// Queue a loved-track sync now (API "sync" button).
pub async fn enqueue_sync(s: &AppState) -> Result<String> {
    s.jobs
        .enqueue("lastfm.sync_loved", "Sync loved tracks with Last.fm", json!({}), EnqueueOpts {
            dedupe_key: Some("lastfm.sync_loved".into()),
            ..Default::default()
        })
        .await
}

/// Forget all sync state (after disconnecting the account).
pub fn reset_sync_state(c: &Connection) -> Result<()> {
    c.execute("DELETE FROM lastfm_loved_snapshot", [])?;
    c.execute("DELETE FROM lastfm_outbox", [])?;
    c.execute("DELETE FROM settings WHERE key = ?1", [SYNCED_AT_KEY])?;
    Ok(())
}

/// Periodic work: scrobble backlog hourly, loved-track sync every 6 hours. Call once at startup.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        // Let startup (migrations, job recovery) settle first.
        tokio::time::sleep(Duration::from_secs(60)).await;
        let mut tick = tokio::time::interval(Duration::from_secs(10 * 60));
        let (mut last_scrobble, mut last_sync) = (0i64, 0i64);
        loop {
            tick.tick().await;
            if connected(&state).is_none() {
                continue;
            }
            let cfg = state.settings.get().integrations;
            let now = time::now_ms();
            if cfg.lastfm_scrobble && now - last_scrobble >= time::HOUR {
                last_scrobble = now;
                enqueue_scrobble(&state, None).await;
            }
            if cfg.lastfm_sync_loved && now - last_sync >= 6 * time::HOUR {
                last_sync = now;
                if let Err(e) = enqueue_sync(&state).await {
                    tracing::warn!(error = %e, "could not queue Last.fm loved sync");
                }
            }
        }
    });
}

// ---------------------------------------------------------------- import most played tracks

/// Most played tracks considered by one import (10 pages of `user.gettoptracks`).
pub const IMPORT_MAX_TRACKS: usize = 10_000;
/// Missing tracks listed by name in the preview and in the job result.
const IMPORT_SAMPLE: usize = 25;

/// The connected user's tracks with at least `min_plays` plays, each with its library track if
/// it has one.
async fn top_tracks_with_library(s: &AppState, min_plays: u32) -> Result<(String, Vec<(jammie_metadata::LfmTrack, Option<String>)>, bool)> {
    let integ = s.integrations.get(&s.settings);
    let (_, user) = integ.lastfm_session(&s.settings).ok_or_else(|| Error::NotConfigured("connect your Last.fm account first".into()))?;
    let lfm = client(&integ)?;
    let pages = (IMPORT_MAX_TRACKS / 1000) as u32;
    let mut tracks = lfm.user_top_tracks(&user, i64::from(min_plays.max(1)), pages).await?;
    let truncated = tracks.len() >= IMPORT_MAX_TRACKS;
    tracks.truncate(IMPORT_MAX_TRACKS);
    let annotated = s
        .db
        .read(move |c| {
            tracks
                .into_iter()
                .map(|t| {
                    let lib = crate::api::remote::library_track_by_name(c, &t.artist, &t.name)?;
                    Ok((t, lib))
                })
                .collect::<Result<Vec<_>>>()
        })
        .await?;
    Ok((user, annotated, truncated))
}

fn top_track(t: &jammie_metadata::LfmTrack) -> jammie_api::LastfmTopTrack {
    jammie_api::LastfmTopTrack { artist: t.artist.clone(), title: t.name.clone(), plays: t.playcount.unwrap_or(0) }
}

/// What importing with `min_plays` would do: counts only, no source lookups.
pub async fn import_preview(s: &AppState, min_plays: u32) -> Result<jammie_api::LastfmImportPreview> {
    let (username, tracks, truncated) = top_tracks_with_library(s, min_plays).await?;
    let in_library = tracks.iter().filter(|(_, lib)| lib.is_some()).count();
    let sample = tracks.iter().filter(|(_, lib)| lib.is_none()).take(IMPORT_SAMPLE).map(|(t, _)| top_track(t)).collect();
    Ok(jammie_api::LastfmImportPreview {
        username,
        min_plays,
        tracks: tracks.len() as u32,
        in_library: in_library as u32,
        missing: (tracks.len() - in_library) as u32,
        sample,
        truncated,
    })
}

/// Queue an import of the most played tracks (one at a time; re-running skips what's there).
pub async fn enqueue_import(s: &AppState, req: jammie_api::LastfmImportRequest) -> Result<String> {
    if req.min_plays == 0 {
        return Err(Error::invalid("the minimum play count must be at least 1"));
    }
    if s.integrations.get(&s.settings).lastfm_session(&s.settings).is_none() {
        return Err(Error::NotConfigured("connect your Last.fm account first".into()));
    }
    s.jobs
        .enqueue(
            "lastfm.import_top",
            format!("Import Last.fm tracks played {}+ times", req.min_plays),
            req,
            EnqueueOpts { dedupe_key: Some("lastfm.import_top".into()), ..Default::default() },
        )
        .await
}

/// `lastfm.import_top` job: for each most played track missing from the library, the best
/// confident match on a streamable provider (source priority order) is downloaded as a child job.
pub async fn job_import_top(ctx: JobCtx) -> Result<Option<Value>> {
    use jammie_sources::matcher::{CONFIDENT, TrackQuery, resolve_track};

    let req: jammie_api::LastfmImportRequest = ctx.payload()?;
    let s = ctx.state.clone();
    ctx.progress(0.0, "Reading your Last.fm history").await;
    let (user, tracks, truncated) = top_tracks_with_library(&s, req.min_plays).await?;
    let sources = s.integrations.get(&s.settings).sources.clone();
    let total = tracks.len();
    let (mut in_library, mut queued, mut errors) = (0usize, 0usize, 0usize);
    let mut not_found: Vec<jammie_api::LastfmTopTrack> = Vec::new();
    for (i, (t, lib)) in tracks.iter().enumerate() {
        ctx.check()?;
        ctx.progress(i as f32 / total.max(1) as f32, format!("{i}/{total}: {} – {}", t.artist, t.name)).await;
        if lib.is_some() {
            in_library += 1;
            continue;
        }
        let q = TrackQuery { title: t.name.clone(), artist: t.artist.clone(), album: None, duration_ms: t.duration_ms, isrc: None };
        let best = match resolve_track(&sources, &q, &[], 1).await {
            Ok(v) => v.into_iter().find(|r| r.score >= CONFIDENT).map(|r| r.track),
            Err(e) if e.is_transient() || matches!(e, Error::NotConfigured(_)) => return Err(e),
            Err(e) => {
                tracing::debug!(error = %e, artist = %t.artist, title = %t.name, "no source for Last.fm track");
                None
            }
        };
        match best {
            Some(remote) => match crate::acquire::enqueue_remote_track(&s, &remote, Some(&ctx.id)).await {
                Ok(_) => queued += 1,
                Err(e) => {
                    tracing::warn!(error = %e, "could not queue a Last.fm import download");
                    errors += 1;
                }
            },
            None => not_found.push(top_track(t)),
        }
    }
    let n_not_found = not_found.len();
    not_found.truncate(IMPORT_SAMPLE);
    Ok(Some(json!({
        "username": user,
        "min_plays": req.min_plays,
        "tracks": total,
        "in_library": in_library,
        "downloads_queued": queued,
        "not_found": n_not_found,
        "not_found_sample": not_found,
        "errors": errors,
        "truncated": truncated,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(artist: &str, title: &str, at: i64) -> Loved {
        Loved { artist: artist.into(), title: title.into(), loved_at: Some(at) }
    }

    #[test]
    fn eligibility() {
        // Too short.
        assert!(!eligible(30_000, Some(30_000), true));
        // Half of a 3-minute track.
        assert!(eligible(90_000, Some(180_000), false));
        assert!(!eligible(89_000, Some(180_000), false));
        // Four minutes of a 20-minute track.
        assert!(eligible(240_000, Some(1_200_000), false));
        assert!(!eligible(239_000, Some(1_200_000), false));
        // Completed plays always count (client knows best), unless the track is too short.
        assert!(eligible(10_000, Some(200_000), true));
        // Unknown duration.
        assert!(eligible(240_000, None, false));
        assert!(eligible(60_000, None, true));
        assert!(!eligible(20_000, None, true));
        assert!(!eligible(120_000, None, false));
    }

    #[test]
    fn verdicts() {
        let now = time::now_ms();
        let meta = TrackMeta {
            artist: "Slowdive".into(),
            title: "Alison".into(),
            album: Some("Souvlaki".into()),
            album_artist: Some("Slowdive".into()),
            track_number: Some(1),
            mbid: None,
            duration_ms: Some(230_000),
        };
        let p = PendingPlay {
            id: "p".into(),
            started_at: now - time::HOUR,
            ms_played: 200_000,
            duration_ms: None,
            completed: false,
            imported: false,
            meta: Some(meta),
        };
        match verdict(&p, now) {
            Verdict::Scrobble(sc) => {
                assert_eq!(sc.timestamp_secs, (now - time::HOUR) / 1000);
                assert_eq!(sc.duration_secs, Some(230), "falls back to the track's duration");
            }
            v => panic!("{v:?}"),
        }
        assert_eq!(verdict(&PendingPlay { started_at: now - 15 * time::DAY, ..p.clone() }, now), Verdict::Never);
        assert_eq!(verdict(&PendingPlay { imported: true, ..p.clone() }, now), Verdict::Never);
        assert_eq!(verdict(&PendingPlay { meta: None, ..p.clone() }, now), Verdict::Never);
        assert_eq!(verdict(&PendingPlay { ms_played: 10_000, ..p.clone() }, now), Verdict::Never);
        assert_eq!(verdict(&PendingPlay { started_at: now + time::MINUTE, ..p.clone() }, now), Verdict::Later);
    }

    #[test]
    fn first_sync_is_a_union() {
        let remote = vec![l("Slowdive", "Alison", 1)];
        let local = vec![l("Ride", "Vapour Trail", 2)];
        let plan = reconcile(&remote, &[], &local, &HashSet::new(), None);
        assert_eq!(plan.love_local, vec![l("Slowdive", "Alison", 1)]);
        assert_eq!(plan.push_love, vec![l("Ride", "Vapour Trail", 2)]);
        assert!(plan.unlove_local.is_empty() && plan.push_unlove.is_empty());
    }

    #[test]
    fn reconciliation_against_snapshot() {
        let last_sync = 1_000;
        let snapshot = vec![
            l("A", "kept", 1),
            l("A", "unloved remotely", 1),
            l("A", "unloved locally", 1),
            l("A", "unloved both", 1),
            l("A", "reloved locally", 1),
        ];
        let remote = vec![l("A", "kept", 1), l("A", "unloved locally", 1), l("A", "new remote", 1500)];
        let local = vec![
            l("A", "kept", 1),
            l("A", "unloved remotely", 1),
            l("a", "Reloved Locally (Remastered)", 2_000),
            l("A", "new local", 1800),
            l("A", "pending", 1900),
        ];
        let pending: HashSet<LoveKey> = [love_key("A", "pending")].into_iter().collect();
        let plan = reconcile(&remote, &snapshot, &local, &pending, Some(last_sync));
        let titles = |v: &[Loved]| v.iter().map(|x| x.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&plan.love_local), vec!["new remote"]);
        assert_eq!(titles(&plan.unlove_local), vec!["unloved remotely"]);
        assert_eq!(titles(&plan.push_unlove), vec!["unloved locally"]);
        assert_eq!(titles(&plan.push_love), vec!["new local", "Reloved Locally (Remastered)"]);
    }

    #[test]
    fn keys_ignore_case_feat_and_versions() {
        assert_eq!(love_key("The Cure", "Lovesong (Remastered)"), love_key("cure", "lovesong"));
        assert_ne!(love_key("The Cure", "Lovesong"), love_key("The Cure", "Lullaby"));
    }

    #[tokio::test]
    async fn local_apply_matches_tracks() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let now = time::now_ms();
            tx.execute(
                "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES ('al', 'Souvlaki', 'souvlaki', 'souvlaki', 'Slowdive', ?1, ?1, ?1)",
                [now],
            )?;
            for (id, title, loved) in [("t1", "Alison (2005 Remaster)", None), ("t2", "Machine Gun", Some(5i64)), ("t3", "Alison Wonderland", None)] {
                tx.execute(
                    "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, loved_at, added_at, created_at, updated_at)
                     VALUES (?1, 'al', ?2, ?3, ?3, 'Slowdive', ?1, ?4, ?5, ?5, ?5)",
                    params![id, title, text::match_key(title), loved, now],
                )?;
                credits::set_track_credits(tx, id, &[credits::Credit::named("Slowdive")])?;
            }
            let plan = Plan {
                love_local: vec![l("slowdive", "Alison", 777), l("Nobody", "Nothing", 1)],
                unlove_local: vec![l("Slowdive", "Machine Gun", 1)],
                ..Default::default()
            };
            assert_eq!(apply_local(tx, &plan)?, (1, 1, 1));
            let loved: Vec<(String, Option<i64>)> = {
                let mut st = tx.prepare("SELECT id, loved_at FROM tracks ORDER BY id")?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?
            };
            assert_eq!(loved, vec![("t1".into(), Some(777)), ("t2".into(), None), ("t3".into(), None)]);
            let ll = local_loved(tx)?;
            assert_eq!(ll.len(), 1);
            assert_eq!(ll[0].1.artist, "Slowdive");
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn pending_plays_load_library_and_remote_metadata() {
        let (_d, db) = crate::enrich::testutil::db().await;
        db.write(|tx| {
            let now = time::now_ms();
            tx.execute(
                "INSERT INTO albums (id, title, title_fold, sort_key, artist_credit, added_at, created_at, updated_at) VALUES ('al', 'Souvlaki', 'souvlaki', 'souvlaki', 'Slowdive', ?1, ?1, ?1)",
                [now],
            )?;
            tx.execute(
                "INSERT INTO tracks (id, album_id, title, title_fold, sort_key, artist_credit, song_group, duration_ms, added_at, created_at, updated_at)
                 VALUES ('t1', 'al', 'Alison', 'alison', 'alison', 'Slowdive feat. X', 't1', 230000, ?1, ?1, ?1)",
                [now],
            )?;
            credits::set_track_credits(tx, "t1", &[credits::Credit::named("Slowdive"), credits::Credit { featured: true, ..credits::Credit::named("X") }])?;
            tx.execute("INSERT INTO plays (id, track_id, started_at, ms_played, completed) VALUES ('p1', 't1', ?1, 230000, 1)", [now - 1000])?;
            let remote = RemoteTrack {
                provider: jammie_api::RemoteProvider::Youtube,
                id: "v".into(),
                url: "https://youtube.com/watch?v=v".into(),
                title: "Song".into(),
                artist: "Band - Topic".into(),
                artists: vec![],
                album: None,
                album_id: None,
                duration_ms: Some(200_000),
                artwork_url: None,
                isrc: None,
                track_number: None,
                disc_number: None,
                year: None,
                streamable: true,
                library_track_id: None,
            };
            tx.execute(
                "INSERT INTO plays (id, remote, started_at, ms_played) VALUES ('p2', ?1, ?2, 150000)",
                params![serde_json::to_string(&remote).unwrap(), now - 500],
            )?;
            let pending = load_pending(tx, 10)?;
            assert_eq!(pending.len(), 2);
            let m1 = pending[0].meta.clone().unwrap();
            assert_eq!((m1.artist.as_str(), m1.album.as_deref(), m1.duration_ms), ("Slowdive", Some("Souvlaki"), Some(230_000)));
            let m2 = pending[1].meta.clone().unwrap();
            assert_eq!((m2.artist.as_str(), m2.duration_ms), ("Band", Some(200_000)));
            assert!(matches!(verdict(&pending[1], time::now_ms()), Verdict::Scrobble(_)), "150 s of a 200 s track");
            mark_scrobbled(tx, &["p1".to_string()], 5)?;
            assert_eq!(load_pending(tx, 10)?.len(), 1);
            Ok(())
        })
        .await
        .unwrap();
    }
}
