# Client protocol

How any Jammie client (the web app today, native desktop/mobile apps later) talks to the
server. All endpoints are under `/api/v1`; the machine-readable contract is
`GET /api/v1/openapi.json` (browsable at `/api/docs`), and TypeScript types are generated
into `web/src/api/gen`. This document explains the parts a schema can't: authentication,
sync, offline files, playback sessions and remote control.

The server is authoritative. Clients keep a local copy for speed and offline use, record
their own mutations as ops, and reconcile by pulling the server's canonical state.

## 1. Authentication

Single owner account; every client is a **device** with its own token.

| Client | How |
|---|---|
| Web | `POST /auth/login {username, password, device_name, platform:"web"}` sets an `HttpOnly; SameSite=Lax` cookie `jammie_session`. Cookie-authenticated requests that change state (and the websocket upgrade) must come from the server's own origin: their `Origin` (scheme, host, port) must match `Host` or the first `X-Forwarded-Host`, `JAMMIE_PUBLIC_URL`, or an entry of `JAMMIE_ALLOWED_ORIGINS`; otherwise `403`. `Origin: null` is always rejected. The server sends no CORS headers. |
| Native | Same login call; use the returned `token` as `Authorization: Bearer <token>`. Store it in the OS keychain. |
| Media elements / casting | `POST /auth/media-token` returns a short-lived (12 h) token `m.<device>.<exp>.<sig>` accepted as `?token=` on `/media/*`, `/ws` and `*/download.zip` only. |

Devices are listed and revoked under `/devices`. Revocation closes the device's websocket
and invalidates its token within a minute (auth cache TTL).

Errors are JSON `{ "error": { "code": "not_found" | "invalid" | "conflict" | "unauthorized" | ..., "message": "..." } }`
with the matching HTTP status. Treat `401` (code `unauthorized`) as "log in again"; the server
uses it only for Jammie's own session. When a third-party service rejects credentials (a wrong
Jellyfin password, an expired Spotify connection) the answer is `422` with code
`upstream_unauthorized`, and the client should show the message instead of signing out.

## 2. Sync: pull

```
GET /sync/changes?since=<cursor>&limit=500[&entities=album,track]
→ { changes: Change[], cursor, has_more }
```

- `change_log` keeps **one row per entity** (its latest op), so the feed is compact: a full
  sync is `since=0`, and a device that was away for months receives each changed entity once.
- `Change = { seq, op: "upsert" | "delete", entity, id, payload? }`. Upserts carry a full
  snapshot (`SyncPayload`): artists, albums (with ordered `track_ids`, genres, tags),
  tracks (summary + tags), playlists (full detail with items) and tags.
- Apply changes in order, then store `cursor`. Loop while `has_more`.
- Sending `since` also acknowledges it (`devices.sync_cursor`), which is shown in
  *Settings → Devices*.
- Entity kinds a client does not store can be skipped with `entities=`; the cursor still
  advances past them.

When to pull: on start, on reconnect, and when the websocket sends
`{"type":"changed","cursor":N}` with `N` greater than your cursor.

## 3. Sync: push (offline mutations)

Mutations made while offline (or always, if the client prefers a single write path) are
recorded locally as ops and pushed in order:

```
POST /sync/push { ops: [{ op_id, at, action }] }
→ { results: [{ op_id, status: "applied" | "duplicate" | "rejected", error? }], cursor }
```

- `op_id` is a client-generated ULID. Ops are **idempotent**: replaying a batch after a
  timeout returns `duplicate` for those already applied. Keep an op until you see its result.
- Each op runs in its own transaction. `rejected` means it can never apply (entity deleted,
  invalid input): drop it and pull. Any other failure (5xx, network) means retry the batch.
- Conflicts resolve as **last writer wins in server arrival order**. After pushing, pull
  from your previous cursor to get the canonical state.
- Ids for things created offline are client-generated: `CreatePlaylist.id`,
  `AddPlaylistItems.item_ids` (track items first, then remote items, in request order).
  Replaying a create with an existing id is a no-op.

Actions: `set_rating`, `set_loved`, `set_tags`, `create_playlist`, `update_playlist`,
`delete_playlist`, `add_playlist_items`, `move_playlist_items`, `remove_playlist_items`,
`report_plays`, `pin`, `unpin`. Plays can also be reported directly with `POST /plays`;
both are idempotent by play id.

### Playlist ordering

Playlist items are ordered by `position`, a **fractional index**: base-62 strings
(`0-9A-Za-z`), compared bytewise, never ending in `0`. The server assigns positions when
inserting or moving (`InsertPosition { mode: start | end | before | after, item_id }`), so
clients do not need to generate them. A client that wants optimistic local ordering can use
the same algorithm (`web/src/lib/fractional.ts`, `crates/jammie-server/src/playlists.rs`).
Smart playlists are evaluated on the server and stored as items, so they sync like manual ones.

## 4. Offline files (pins)

Each device declares what it wants available offline:

```
PUT /sync/pins { pins: [{ entity_type: album | playlist | artist | track, entity_id, quality }] }
GET /sync/pins → { pins, tracks: [{ track_id, quality, etag, size_bytes, codec }], total_bytes }
```

The server expands pins to concrete tracks (highest requested quality wins when pins
overlap). For each track:

- download `GET /media/tracks/{id}/download?quality=<q>` (supports `Range`, sends
  `Content-Length` and an `ETag` equal to the pin's `etag`);
- keep the file while the track is listed; delete files no longer listed;
- re-download when `etag` changes (better source, different quality or bitrate).

Each device has its own pins and quality (`Device.settings.offline_quality`); nothing about
one device's offline state affects another. Re-fetch pins after `changed` events that
touch albums, playlists or tracks.

## 5. Streaming

```
GET /media/tracks/{id}/playback?quality=high&codecs=opus,aac,mp3 → PlaybackInfo
GET /media/tracks/{id}/stream?quality=...&codecs=...
```

`PlaybackInfo` tells the client what it will get (original or transcode, codec, bitrate,
ReplayGain-style `gain_db`/`peak` relative to -18 LUFS) and the URL to play. Original files
are served with `Range` support; transcodes are cached on the server. Remote (stream-only)
tracks are proxied through `/media/remote/{provider}/{id}/stream`. Artwork:
`/media/art/{hash}?size=64..1024` (immutable, cache forever).

## 6. Websocket and playback sessions

`GET /api/v1/ws` (cookie, bearer header, or `?token=`). JSON text frames, tagged by `type`.

Server → client:

| type | meaning |
|---|---|
| `hello` | `{device_id, server_version, cursor}`, sent first |
| `changed` | `{cursor, entities}`, library/sync data changed: pull |
| `job` | `{job}`, background job progress (imports, downloads, enrichment) |
| `session` | `{session}`, another device's playback state changed |
| `session_ended` | `{device_id}`, a device went offline |
| `command` | `{from_device_id, command}`, remote control addressed to you |
| `notification` | `{level, message}` |
| `pong` | reply to `ping` |

Client → server: `ping`, `state {state: PlaybackState}` (on every change, throttle to 1/s),
`idle`, `command {target_device_id, command}`.

The server persists each device's `PlaybackState` (queue, index, position, shuffle,
repeat: `off` | `all` | `endless`, context), so another device can **take over**: read
`GET /sessions/{device_id}`, start playing that queue at that position, and send `stop` to
the old device. Commands (`play`, `pause`, `toggle`, `next`, `previous`, `seek`,
`set_volume`, `set_shuffle`, `set_repeat`, `play_queue`, `enqueue`, `take_over`, `stop`) can
also be sent over HTTP with `POST /sessions/{device_id}/command` (409 if the device is
offline). Devices without a websocket can report state with `PUT /sessions/me`.

The server sends websocket pings every 25 s and drops connections silent for 90 s.
After a disconnect, reconnect with backoff and pull changes since your cursor.
