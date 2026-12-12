//! Device sync. The server is authoritative:
//! - **pull**: `change_log` holds one row per entity (latest op), so `changes?since=cursor`
//!   is a compact, resumable feed of full entity snapshots;
//! - **push**: clients replay mutations recorded offline as idempotent ops (`op_id`);
//! - **pins**: each device declares what it keeps offline; the server expands pins to the
//!   concrete files (with ETags) the device should hold.
//!
//! See docs/PROTOCOL.md.

pub mod sessions;
pub mod ws;

use std::collections::{HashMap, HashSet};

use jammie_api::*;
use jammie_core::db::util::Params;
use jammie_core::{Error, Result, time};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::library::{self, edit, summary, tags};
use crate::media::{self, Delivery};
use crate::playlists::{self, NewItem};
use crate::state::AppState;

pub const ENTITIES: &[&str] = &["artist", "album", "track", "playlist", "tag"];

pub fn current_cursor(c: &Connection) -> Result<i64> {
    Ok(c.query_row("SELECT COALESCE(MAX(seq), 0) FROM change_log", [], |r| r.get(0))?)
}

// ---------------------------------------------------------------------------------------------
// Pull
// ---------------------------------------------------------------------------------------------

pub fn changes(c: &Connection, q: &ChangesQuery) -> Result<ChangesResponse> {
    let since = q.since.unwrap_or(0).max(0);
    let limit = q.limit.unwrap_or(500).clamp(1, 2000) as usize;
    let wanted: Vec<&str> = match q.entities.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(list) => {
            let v: Vec<&str> = list.split(',').map(str::trim).filter(|e| ENTITIES.contains(e)).collect();
            if v.is_empty() {
                return Err(Error::invalid("entities must list artist, album, track, playlist or tag"));
            }
            v
        }
        None => ENTITIES.to_vec(),
    };
    let max = current_cursor(c)?;
    let mut ps = Params::new();
    let s1 = ps.push(since);
    let s2 = ps.push(max);
    let ents = ps.push_list(wanted.iter().map(|s| s.to_string()));
    let mut st = c.prepare(&format!(
        "SELECT seq, entity, entity_id, op FROM change_log WHERE seq > {s1} AND seq <= {s2} AND entity IN ({ents}) ORDER BY seq LIMIT {}",
        limit + 1
    ))?;
    let mut rows: Vec<(i64, String, String, String)> =
        st.query_map(&ps.as_params()[..], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let cursor = if has_more { rows.last().map(|r| r.0).unwrap_or(since) } else { max.max(since) };

    // Batch-load payloads per entity type.
    let ids_of = |kind: &str| -> Vec<String> { rows.iter().filter(|r| r.1 == kind && r.3 == "upsert").map(|r| r.2.clone()).collect() };
    let mut payloads: HashMap<(String, String), SyncPayload> = HashMap::new();

    let artist_ids = ids_of("artist");
    for a in summary::artist_summaries(c, &artist_ids)? {
        let tags = summary::tag_refs(c, "artist", &a.id)?;
        payloads.insert(("artist".into(), a.id.clone()), SyncPayload::Artist(ArtistSync { artist: a, tags }));
    }
    let album_ids = ids_of("album");
    let mut album_genres = summary::top_genres(c, "album", &album_ids, 10)?;
    let mut tracks_of = c.prepare_cached("SELECT id FROM tracks WHERE album_id = ?1 ORDER BY disc_number, track_number, sort_key")?;
    for a in summary::album_summaries(c, &album_ids)? {
        let track_ids: Vec<String> = tracks_of.query_map([&a.id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let tags = summary::tag_refs(c, "album", &a.id)?;
        let genres = album_genres.remove(&a.id).unwrap_or_default();
        payloads.insert(("album".into(), a.id.clone()), SyncPayload::Album(AlbumSync { album: a, track_ids, genres, tags }));
    }
    let track_ids = ids_of("track");
    for t in summary::track_summaries(c, &track_ids)? {
        let tags = summary::tag_refs(c, "track", &t.id)?;
        payloads.insert(("track".into(), t.id.clone()), SyncPayload::Track(TrackSync { track: t, tags }));
    }
    for id in ids_of("playlist") {
        if let Ok(p) = playlists::detail(c, &id) {
            payloads.insert(("playlist".into(), id), SyncPayload::Playlist(p));
        }
    }
    let tag_ids = ids_of("tag");
    if !tag_ids.is_empty() {
        let mut ps = Params::new();
        let list = ps.push_list(tag_ids.iter().cloned());
        let mut st = c.prepare(&format!("SELECT id, name, color FROM tags WHERE id IN ({list})"))?;
        for t in st.query_map(&ps.as_params()[..], |r| Ok(TagRef { id: r.get(0)?, name: r.get(1)?, color: r.get(2)? }))? {
            let t = t?;
            payloads.insert(("tag".into(), t.id.clone()), SyncPayload::Tag(t));
        }
    }

    let changes = rows
        .into_iter()
        .map(|(seq, entity, id, op)| {
            let payload = if op == "upsert" { payloads.remove(&(entity.clone(), id.clone())) } else { None };
            // An upsert whose entity vanished in between is reported as a delete.
            let op = if op == "upsert" && payload.is_some() { ChangeOp::Upsert } else { ChangeOp::Delete };
            Change { seq, op, entity, id, payload }
        })
        .collect();
    Ok(ChangesResponse { changes, cursor, has_more })
}

/// Remember the cursor a device acknowledged (sent back as `since`).
pub fn ack_cursor(tx: &Transaction, device_id: &str, since: i64) -> Result<()> {
    tx.execute("UPDATE devices SET sync_cursor = ?2 WHERE id = ?1 AND sync_cursor < ?2", params![device_id, since])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Push
// ---------------------------------------------------------------------------------------------

fn et_name(et: EntityType) -> &'static str {
    library::et_str(et)
}

/// Side effects to run after the op's transaction committed.
#[derive(Default)]
struct After {
    loved: Vec<(String, bool)>,
    plays: bool,
}

fn apply(tx: &Transaction, device_id: &str, action: &SyncAction, radio_items: Option<Vec<NewItem>>, after: &mut After) -> Result<()> {
    match action {
        SyncAction::SetRating { entity, id, rating } => edit::set_rating(tx, *entity, id, *rating),
        SyncAction::SetLoved { entity, id, loved } => {
            if edit::set_loved(tx, *entity, id, *loved)? && *entity == EntityType::Track {
                after.loved.push((id.clone(), *loved));
            }
            Ok(())
        }
        SyncAction::SetTags { entity, id, tags: names } => {
            library::ensure_exists(tx, *entity, id)?;
            tags::set_for(tx, et_name(*entity), id, names).map(|_| ())
        }
        SyncAction::CreatePlaylist { playlist } => playlists::create(tx, playlist, radio_items).map(|_| ()),
        SyncAction::UpdatePlaylist { id, patch } => playlists::update(tx, id, patch),
        SyncAction::DeletePlaylist { id } => match playlists::delete(tx, id) {
            Err(Error::NotFound(_)) => Ok(()), // already gone: the goal is reached
            other => other,
        },
        SyncAction::AddPlaylistItems { playlist_id, items } => {
            let mut v: Vec<NewItem> = items.track_ids.iter().cloned().map(NewItem::Track).collect();
            v.extend(playlists::remote_to_items(tx, items.remote.clone())?);
            playlists::add(tx, playlist_id, v, items.at.as_ref(), items.item_ids.as_deref()).map(|_| ())
        }
        SyncAction::MovePlaylistItems { playlist_id, items } => playlists::move_items(tx, playlist_id, items),
        SyncAction::RemovePlaylistItems { playlist_id, item_ids } => playlists::remove_items(tx, playlist_id, item_ids).map(|_| ()),
        SyncAction::ReportPlays { plays } => {
            let r = crate::plays::record(tx, device_id, plays)?;
            if r.accepted > 0 {
                after.plays = true;
            }
            Ok(())
        }
        SyncAction::Pin { pin } => add_pin(tx, device_id, pin),
        SyncAction::Unpin { entity_type, entity_id } => {
            tx.execute(
                "DELETE FROM device_pins WHERE device_id = ?1 AND entity_type = ?2 AND entity_id = ?3",
                params![device_id, et_name(*entity_type), entity_id],
            )?;
            Ok(())
        }
    }
}

fn rejectable(e: &Error) -> bool {
    matches!(e, Error::NotFound(_) | Error::Invalid(_) | Error::Conflict(_) | Error::Forbidden(_))
}

/// Apply ops in order, each in its own transaction. Validation failures reject that op only;
/// infrastructure failures abort (the client retries the batch; applied ops are deduplicated).
pub async fn push(s: &AppState, device_id: &str, req: PushRequest) -> Result<PushResponse> {
    if req.ops.len() > 1000 {
        return Err(Error::invalid("at most 1000 ops per push"));
    }
    let mut results = Vec::with_capacity(req.ops.len());
    let mut after = After::default();
    for op in req.ops {
        if op.op_id.is_empty() || op.op_id.len() > 64 {
            results.push(OpResult { op_id: op.op_id, status: OpStatus::Rejected, error: Some("invalid op_id".into()) });
            continue;
        }
        // Radio playlists created offline are generated now (outside the write transaction).
        let radio_items = match &op.action {
            SyncAction::CreatePlaylist { playlist } if playlist.kind == Some(PlaylistKind::Radio) => match &playlist.radio {
                Some(r) => match crate::reco::generate(s, r.clone()).await {
                    Ok(resp) => Some(playlists::radio_items(&resp.tracks)),
                    Err(e) => {
                        results.push(OpResult { op_id: op.op_id, status: OpStatus::Rejected, error: Some(e.0.to_string()) });
                        continue;
                    }
                },
                None => None,
            },
            _ => None,
        };
        let dev = device_id.to_string();
        let op_id = op.op_id.clone();
        let action = op.action;
        let (status, error, local_after) = s
            .db
            .write(move |tx| {
                let done: Option<String> = tx.query_row("SELECT result FROM sync_ops WHERE op_id = ?1", [&op_id], |r| r.get(0)).optional()?;
                if done.is_some() {
                    return Ok((OpStatus::Duplicate, None, After::default()));
                }
                let mut a = After::default();
                // Savepoint so a rejected op leaves no partial writes but is still recorded.
                tx.execute_batch("SAVEPOINT op")?;
                let res = apply(tx, &dev, &action, radio_items, &mut a);
                let (status, error) = match res {
                    Ok(()) => {
                        tx.execute_batch("RELEASE op")?;
                        (OpStatus::Applied, None)
                    }
                    Err(e) if rejectable(&e) => {
                        tx.execute_batch("ROLLBACK TO op; RELEASE op")?;
                        a = After::default();
                        (OpStatus::Rejected, Some(e.to_string()))
                    }
                    Err(e) => return Err(e),
                };
                let result = serde_json::json!({ "status": status, "error": error }).to_string();
                tx.execute("INSERT INTO sync_ops (op_id, device_id, received_at, result) VALUES (?1, ?2, ?3, ?4)", params![op_id, dev, time::now_ms(), result])?;
                Ok((status, error, a))
            })
            .await?;
        after.loved.extend(local_after.loved);
        after.plays |= local_after.plays;
        results.push(OpResult { op_id: op.op_id, status, error });
    }
    for (track, loved) in after.loved {
        crate::lastfm::on_loved_changed(s, &track, loved).await;
    }
    if after.plays {
        crate::lastfm::on_plays_recorded(s).await;
    }
    let cursor = s.db.read(current_cursor).await?;
    Ok(PushResponse { results, cursor })
}

// ---------------------------------------------------------------------------------------------
// Pins
// ---------------------------------------------------------------------------------------------

fn quality_rank(q: StreamQuality) -> u8 {
    match q {
        StreamQuality::Original => 3,
        StreamQuality::High => 2,
        StreamQuality::Medium => 1,
        StreamQuality::Low => 0,
    }
}

fn parse_quality(s: &str) -> StreamQuality {
    match s {
        "high" => StreamQuality::High,
        "medium" => StreamQuality::Medium,
        "low" => StreamQuality::Low,
        _ => StreamQuality::Original,
    }
}

const PIN_TYPES: &[EntityType] = &[EntityType::Album, EntityType::Playlist, EntityType::Track, EntityType::Artist];

fn add_pin(tx: &Transaction, device_id: &str, pin: &DevicePin) -> Result<()> {
    if !PIN_TYPES.contains(&pin.entity_type) {
        return Err(Error::invalid("only albums, playlists, tracks and artists can be pinned"));
    }
    library::ensure_exists(tx, pin.entity_type, &pin.entity_id)?;
    tx.execute(
        "INSERT INTO device_pins (device_id, entity_type, entity_id, quality, created_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(device_id, entity_type, entity_id) DO UPDATE SET quality = excluded.quality",
        params![device_id, et_name(pin.entity_type), pin.entity_id, media::quality_str(pin.quality), time::now_ms()],
    )?;
    Ok(())
}

pub fn set_pins(tx: &Transaction, device_id: &str, pins: &[DevicePin]) -> Result<()> {
    if pins.len() > 20_000 {
        return Err(Error::invalid("too many pins"));
    }
    tx.execute("DELETE FROM device_pins WHERE device_id = ?1", [device_id])?;
    for p in pins {
        match add_pin(tx, device_id, p) {
            Err(Error::NotFound(_)) => {} // deleted meanwhile; drop silently
            other => other?,
        }
    }
    Ok(())
}

/// Pins of a device and the track ids they cover (with the best requested quality per track).
fn pinned_tracks(c: &Connection, device_id: &str) -> Result<(Vec<DevicePin>, Vec<(String, StreamQuality)>)> {
    let mut st = c.prepare("SELECT entity_type, entity_id, quality FROM device_pins WHERE device_id = ?1 ORDER BY created_at")?;
    let raw: Vec<(String, String, String)> = st.query_map([device_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let mut pins = Vec::new();
    let mut best: HashMap<String, StreamQuality> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (et, id, q) in raw {
        let Ok(entity_type) = library::parse_et(&et) else { continue };
        let quality = parse_quality(&q);
        let sql = match entity_type {
            EntityType::Album => "SELECT id FROM tracks WHERE album_id = ?1 ORDER BY disc_number, track_number",
            EntityType::Playlist => "SELECT track_id FROM playlist_items WHERE playlist_id = ?1 AND track_id IS NOT NULL ORDER BY position",
            EntityType::Artist => {
                "SELECT t.id FROM track_artists ta JOIN tracks t ON t.id = ta.track_id WHERE ta.artist_id = ?1 AND ta.role = 'main' ORDER BY t.album_id, t.disc_number, t.track_number"
            }
            EntityType::Track => "SELECT id FROM tracks WHERE id = ?1",
            _ => continue,
        };
        let mut st = c.prepare_cached(sql)?;
        let ids: Vec<String> = st.query_map([&id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for t in ids {
            let e = best.entry(t.clone()).or_insert(quality);
            if quality_rank(quality) > quality_rank(*e) {
                *e = quality;
            }
            if seen.insert(t.clone()) {
                order.push(t);
            }
        }
        pins.push(DevicePin { entity_type, entity_id: id, quality });
    }
    let tracks = order.into_iter().map(|t| {
        let q = best[&t];
        (t, q)
    });
    Ok((pins, tracks.collect()))
}

pub async fn pins(s: &AppState, device_id: &str) -> Result<PinsResponse> {
    let dev = device_id.to_string();
    let (pins, tracks, sources) = s
        .db
        .read(move |c| {
            let (pins, tracks) = pinned_tracks(c, &dev)?;
            let ids: Vec<String> = tracks.iter().map(|t| t.0.clone()).collect();
            let sources = media::sources_for_many(c, &ids)?;
            Ok((pins, tracks, sources))
        })
        .await?;
    let priority = s.settings.get().library.source_priority;
    let supported = media::parse_codecs(None);
    let mut out = Vec::with_capacity(tracks.len());
    let mut total: i64 = 0;
    for (track_id, quality) in tracks {
        let Some(srcs) = sources.get(&track_id) else { continue };
        let Some(src) = media::choose(srcs, None, &priority) else { continue };
        let (codec, size) = match media::plan(s, &src, quality, &supported) {
            Ok(Delivery::Original) => (src.codec.clone(), src.size_bytes),
            Ok(Delivery::Transcode(o)) => (Some(o.codec.name().to_string()), src.duration_ms.map(|d| d * o.bitrate_kbps as i64 / 8)),
            Ok(Delivery::Remote { .. }) => (None, src.duration_ms.map(|d| d * 160 / 8)),
            Err(_) => continue, // not playable (e.g. Spotify-only)
        };
        total += size.unwrap_or(0);
        out.push(OfflineTrack { etag: media::etag_for(s, &src, quality), track_id, quality, size_bytes: size, codec });
    }
    Ok(PinsResponse { pins, tracks: out, total_bytes: total })
}
