# Jammie — Architecture

Jammie is a self-hosted, single-user music server and web client. It keeps your library in
S3-compatible storage and its metadata in SQLite, and it knows how to find, stream and download
music from YouTube, SoundCloud and Bandcamp (with Spotify as a discovery/metadata source).

This document is the contract between the components. Keep it current.

## Operator decisions (fixed)

| Topic | Decision |
|---|---|
| Users | **Single owner account.** Multiple *devices* (each with its own token, sync cursor, offline pins). |
| Spotify | **Discover + match only.** Search/metadata/discographies/playlist import. Audio is always resolved on another provider. No ripping, no Web Playback SDK. |
| RateYourMusic | **Opt-in scraper**, off by default, slow (≥ 10 s between requests), cached forever, optional session cookie. MusicBrainz / Last.fm / Discogs always fill gaps. |
| S3 layout | **Content addressed.** `audio/<h0h1>/<h2h3>/<sha256>.<ext>`, `art/<h0h1>/<sha256>.<ext>`, `backups/…`. Metadata lives only in SQLite. "Export to folder tree" is provided separately. |

## Repository layout

```
Cargo.toml                workspace
crates/
  jammie-core/            config, SQLite pool + migrations, text normalisation, ids, http client,
                          throttling, provider cache. No knowledge of HTTP API.
  jammie-api/             Wire DTOs shared by server and clients (serde + ts-rs + utoipa).
                          `cargo test -p jammie-api` regenerates web/src/api/gen/*.ts
  jammie-media/           ffmpeg/ffprobe/lofty: probe, hash, chromaprint, loudness (EBU R128),
                          transcode, artwork resize + dominant colour, tag writing for export.
  jammie-metadata/        MusicBrainz, AcoustID, Cover Art Archive, Last.fm, Discogs, Deezer
                          (artist images), RateYourMusic (opt-in), genre taxonomy, album matcher.
  jammie-sources/         External sources: YouTube Music (InnerTube), yt-dlp, SoundCloud,
                          Bandcamp, Spotify (metadata only), cross-source matcher.
  jammie-server/          axum app: auth, API, jobs, ingest pipeline, library service, search,
                          recommendations, sync, Jellyfin import, Last.fm sync, backups, SPA.
web/                      Vite + React + TypeScript + Zustand + TanStack Query + Tailwind
deploy/                   Dockerfile, docker-compose (MinIO), Kubernetes (kustomize)
docs/                     this file, PROTOCOL.md (sync + API for native clients), RECOMMENDATIONS.md
```

Provider crates (`media`, `metadata`, `sources`) depend only on `jammie-core`. They expose plain
Rust types; the server maps them to API DTOs. They never read settings from the DB — the server
constructs them with credentials and rebuilds them when settings change.

## Runtime

* One process, one pod. `tokio` runtime; blocking work (SQLite, hashing, image ops) runs on the
  blocking pool.
* **SQLite** (WAL) at `$JAMMIE_DATA_DIR/jammie.db`. One writer connection (serialised through an
  async mutex) + N reader connections. All writes go through `Db::write(|tx| …)` which runs in an
  `IMMEDIATE` transaction.
* **Object storage** through `object_store` (S3 or local filesystem for dev).
* **Disk cache** at `$JAMMIE_CACHE_DIR` (can be an `emptyDir`): originals fetched from S3,
  transcodes, resized artwork, staging for imports. LRU-evicted by size.
* **In-memory caches** (`moka`): provider responses, resolved stream URLs, hot DTOs.
* **Backups**: periodic `VACUUM INTO` snapshot uploaded to `backups/` in the bucket; on startup, if
  the DB file is missing and a backup exists, it is restored (so a pod can be rescheduled without a
  PVC and still recover).
* External binaries in the image: `ffmpeg`, `ffprobe`, `yt-dlp` (self-updating into the cache dir),
  `deno` (JS runtime yt-dlp needs for YouTube).

## Data model (SQLite)

See `crates/jammie-core/src/db/migrations/*.sql` — that is the source of truth. Concepts:

* **artist** — person/group. `mbid` when known.
* **album** — the *abstract* album (MusicBrainz release-group level). Different editions/sources
  of the same album collapse into one album row. Tracks that only exist in some editions are
  flagged `is_bonus` with an `edition` label.
* **track** — a position on an album. `song_group` links the same song across albums (single vs
  album vs compilation); "most played songs" and search group by `song_group`.
* **source** — one concrete way to play a track: `kind=file` (an object in our bucket, with codec,
  bitrate, fingerprint, loudness) or `kind=remote` (YouTube/SoundCloud/Bandcamp stream reference).
  A track can have many sources — *this is how "same song from multiple sources" is shown as one
  item*. Playback picks the best source by `quality_score` unless the user pinned a preferred one.
* **external_links** — entity ↔ provider ids/urls (MusicBrainz, Spotify, Bandcamp, RYM, …).
* **remote_albums** — an artist's discography entries that are *not* (or not fully) in the library,
  with per-provider availability. Powers "other albums by this artist, found on YouTube/Bandcamp…".
* **genres / genre_aliases / entity_genres / effective_genres** — genres per source
  (`user > rym > musicbrainz > discogs > lastfm > file`) with weights; `effective_genres` is the
  materialised, merged result used by search and recommendations. Genres form a tree.
* **tags / entity_tags** — user tags on artists, albums, tracks.
* **ratings / loved** — columns on artist/album/track (rating 0–10 = half stars).
* **field_overrides** — user edits. Enrichment never overwrites an overridden field. The first
  edit of a field also stores what it held before (`previous`, with its provenance), so
  `DELETE …/overrides/{field}` restores that value and hands the field back to enrichment.
  `provenance` (JSON) on each entity records where each field came from.
* **plays** — append-only listening history (idempotent by client-generated id). `track_stats`
  is maintained by trigger.
* **playlists / playlist_items** — manual, smart (query language), or radio snapshots. Items use
  fractional-index `position` strings so offline edits from several devices merge cleanly. Items
  may reference remote tracks (not in library).
* **jobs** — durable background job queue.
* **change_log** — sync feed, maintained by triggers, compacted to one row per entity.
* **devices / device_pins / playback_sessions / sync_ops** — device registry, offline pins,
  now-playing state per device, push idempotency.
* **search_fts (trigram) / search_words (unicode61)** — FTS5 indices, rebuilt from
  `search_dirty` by a background indexer.
* **provider_cache** — cached provider responses (JSON) with TTL.

IDs are ULIDs (26-char strings). Timestamps are Unix **milliseconds** (`i64`).

## Text handling (non-English is first class)

`jammie_core::text`:

* `fold(s)` — NFKC → full Unicode case fold → strip combining marks **only** on Latin/Greek/
  Cyrillic bases (so `Björk→bjork`, but Devanagari/Thai/Japanese marks are preserved) → NFC.
* `translit(s)` — `any_ascii(fold(s))`: `Кино→kino`, `ポルノグラフィティ→porunogurafiti`,
  `Sigur Rós→sigur ros`.
* Search documents index *both* folded and transliterated text; queries are matched against both.
* `sort_key(s)` — transliterated, article-stripped (`The/A/Die/Les/…`), used for ordering and A–Z
  jump bars. Display always uses the original string. The UI renders names with `dir="auto"`.
* `clean_title(s)` — strips noise (`(Official Video)`, `[HD]`, `- 2011 Remaster`, `(feat. X)`) for
  matching only — never for display.

## Ingest pipeline

Every path into the library (upload, server folder, Jellyfin, yt-dlp download, Bandcamp purchase)
produces *staged files* grouped into an **import batch** (≈ one album) and enqueues
`ingest.batch`:

1. **Analyse** each file: sha256 (dedupe — identical bytes are never stored twice), lofty tags +
   ffprobe stream info, Chromaprint fingerprint, EBU R128 loudness.
2. **Match against library**: MBIDs from tags → existing entities; else normalised
   (album artist, album title) and per-track (fingerprint | mb recording id | title+duration).
   Matches attach as additional **sources** to existing tracks.
3. **Commit**: upload object to S3, create/merge artist/album/track/source rows, cover art
   (embedded > folder image > Cover Art Archive), mark `metadata_state='pending'`.
4. **Enrich** (`enrich.album`, async): MusicBrainz identification (tags → AcoustID → search;
   beets-style weighted distance). Confident matches apply automatically (downloads from
   YouTube/SoundCloud always auto-apply best match); ambiguous ones get `match_candidates` and
   `metadata_state='review'`. Then genres (RYM if enabled, MB, Discogs, Last.fm), artist info
   (bio, image via Deezer/Wikidata), similar artists. If identification reveals the album already
   exists (same release group), the albums are merged.

## External sources

`jammie_sources::Provider` (YouTube Music, SoundCloud, Bandcamp, Spotify) supports search,
artist/album lookup, stream resolution (not Spotify) and download (via yt-dlp; Bandcamp purchases
via cookie). The cross-source matcher scores candidates on cleaned title, artist, duration (±3 s),
ISRC and track count, and returns explained matches. Spotify items are always resolved to another
provider before playing or downloading; provider priority is configurable (default
Bandcamp > SoundCloud > YouTube Music).

Streaming from a source proxies the resolved URL through the server (YouTube URLs are IP-locked)
with Range support.

### Integration credentials and sign-in

Credentials live in the settings secret store (`settings.rs`, write-only through the API).
Accounts are connected with the service's own consent flow where one exists (`oauth/`, `api/oauth.rs`):

| Service | How the owner connects | Stored |
|---|---|---|
| Spotify | "Connect Spotify": Authorization Code + PKCE with their app's client id (no secret). Client credentials remain a fallback when a secret is set. | grant (access + refresh token) |
| SoundCloud | Nothing to set up: api-v2 with the client id of SoundCloud's web player (registering an app needs Artist Pro). Optional account: the pasted `oauth_token` cookie of a soundcloud.com session | session token |
| Last.fm | "Connect Last.fm": web auth (`cb` carries the `state`), session key | session key |
| Jellyfin (import) | Quick Connect code approved in Jellyfin → access token handed to the import wizard (not stored); username/password or API key as fallbacks | nothing |
| Discogs, AcoustID | Pasted personal token / application key (a redirect flow would need more setup than it saves) | token / key |
| Bandcamp, YouTube, RYM | No sign-in API for apps: pasted identity cookie, uploaded cookies.txt (filtered to YouTube/Google), pasted cookie | cookie |

`state` values are single-use, bound to the device, kept in memory for 10 minutes. Provider
clients receive a `TokenSource` instead of a token: they ask it on every request, it refreshes
shortly before expiry (or after a 401) under a per-service lock and persists the new tokens
without bumping the settings version, so refreshed tokens apply without rebuilding the clients.
Connecting or disconnecting does bump it.

## Search

Query language (also used by smart playlists):

```
free text            matches names/artists/albums/genres/tags (partial, accent/script-insensitive)
artist:"my bloody"   album:loveless   title:soon   genre:shoegaze   tag:summer
year:1991  year:1988..1995  rating:>=8  plays:>10  added:<30d  played:>1y  loved:true
is:lossless  is:remote  is:single (single, or a complete one-track release)  source:youtube  type:album|ep|single|track|artist
-genre:metal (negate)   "exact phrase"   sort:plays|added|rating|year|random
```

Free text uses the trigram index for terms ≥ 3 chars, prefix matching in the word index for
shorter terms, and a fuzzy (Jaro-Winkler) fallback on artist/album names when results are thin.
Ranking = bm25 + exact/prefix boosts + log(play count) + rating. The response includes the parsed
query so the UI can show how it was understood.

## Recommendations (explainable)

See `docs/RECOMMENDATIONS.md`. Radio = seeds → seed profile (genre vector, artist set, era, tags)
→ candidate generation (same/similar artists, shared genres/tags, co-listening) → scoring with
named features × user-tunable weights → diversity re-ranking. Every result carries its feature
contributions and human-readable reasons; the response carries the seed profile and weights.

## Sync protocol

See `docs/PROTOCOL.md`. Summary: the server is authoritative. Clients pull an ordered change feed
(`GET /api/v1/sync/changes?since=<cursor>`), keep their own local store, and push queued offline
mutations as idempotent ops (`POST /api/v1/sync/push`). Real-time notifications and remote
control travel over `GET /api/v1/ws`. Offline audio is pinned per device and fetched from
`/api/v1/media/tracks/{id}/download`.

## API conventions

* Base path `/api/v1`. JSON, `snake_case`. Errors: `{ "error": { "code": "...", "message": "..." } }`.
* Auth: `Authorization: Bearer <device token>` (native) or the `jammie_session` HttpOnly cookie
  (web). Media endpoints also accept `?token=` for players that can't set headers.
* Lists: `?limit=&cursor=` → `{ items, next_cursor, total }`.
* OpenAPI document at `/api/v1/openapi.json`, docs UI at `/api/docs`.
