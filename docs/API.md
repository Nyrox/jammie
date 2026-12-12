# Jammie HTTP API (v1)

All request/response bodies are JSON types from `crates/jammie-api` (TypeScript: `web/src/api/gen/*.ts`).
The machine-readable OpenAPI document is served at `/api/v1/openapi.json`.

* Base path: `/api/v1`
* Auth: `Authorization: Bearer <token>` **or** cookie `jammie_session=<token>` (set by login/setup).
  Media endpoints (`/media/...`) additionally accept `?token=<token>`.
* Errors: non-2xx with `ApiError` body `{ "error": { "code", "message" } }`. Codes: `not_found`,
  `invalid`, `conflict`, `unauthorized`, `forbidden`, `not_configured`, `upstream`, `rate_limited`, `internal`.
* Pagination: `?limit=&cursor=` → `Page<T>`.
* `ListQuery` = `?limit&cursor&sort&order&q&seed&letter` (`q` is a query-language filter, see ARCHITECTURE.md).

Legend: `→` response type. `204` = empty response.

## Server & auth

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/server/info` (no auth) | | `ServerInfo` |
| POST | `/auth/setup` (no auth, only when `setup_required`) | `SetupRequest` | `LoginResponse` + cookie |
| POST | `/auth/login` (no auth) | `LoginRequest` | `LoginResponse` + cookie |
| POST | `/auth/logout` | | 204 (revokes current device token, clears cookie) |
| GET | `/auth/me` | | `Me` |
| PUT | `/auth/password` | `ChangePassword` | 204 |
| POST | `/auth/media-token` | | `MediaToken` |
| GET | `/devices` | | `Device[]` |
| PATCH | `/devices/{id}` | `UpdateDevice` | `Device` |
| DELETE | `/devices/{id}` | | 204 (revoke) |

## Library

| Method | Path | Body / Query | Response |
|---|---|---|---|
| GET | `/library/stats` | | `LibraryStats` |
| GET | `/artists` | `ListQuery` (sort: `ArtistSort`) | `Page<ArtistSummary>` |
| GET | `/artists/letters` | `ListQuery` | `LetterIndex` |
| GET | `/artists/{id}` | | `ArtistDetail` |
| PATCH | `/artists/{id}` | `ArtistPatch` | `ArtistDetail` |
| DELETE | `/artists/{id}/overrides/{field}` | | `ArtistDetail` |
| POST | `/artists/{id}/merge` | `MergeRequest` | `ArtistDetail` |
| GET | `/artists/{id}/tracks` | `ListQuery` | `Page<TrackSummary>` (all tracks by artist) |
| GET | `/artists/{id}/similar` | | `SimilarArtists` |
| GET | `/artists/{id}/discography` | | `Discography` (triggers refresh when stale) |
| POST | `/artists/{id}/discography/refresh` | | `JobRef` |
| POST | `/artists/{id}/discography/{entry_id}/dismiss` | | 204 |
| POST | `/artists/{id}/enrich` | | `JobRef` (refresh bio/image/genres/similar) |
| GET | `/albums` | `ListQuery` (sort: `AlbumSort`) | `Page<AlbumSummary>` |
| GET | `/albums/letters` | `ListQuery` | `LetterIndex` |
| GET | `/albums/{id}` | | `AlbumDetail` |
| PATCH | `/albums/{id}` | `AlbumPatch` | `AlbumDetail` |
| DELETE | `/albums/{id}` | `?delete_files=true` | 204 |
| DELETE | `/albums/{id}/overrides/{field}` | | `AlbumDetail` |
| POST | `/albums/{id}/merge` | `MergeRequest` | `AlbumDetail` |
| POST | `/albums/{id}/identify` | `IdentifyRequest` | `IdentifyResponse` |
| POST | `/albums/{id}/apply-match` | `ApplyMatchRequest` | `AlbumDetail` |
| POST | `/albums/{id}/enrich` | | `JobRef` |
| GET | `/albums/{id}/covers` | | `CoverCandidate[]` |
| PUT | `/albums/{id}/cover` | raw image body (`Content-Type: image/*`) | `AlbumDetail` |
| POST | `/albums/{id}/cover/url` | `SetCoverUrl` | `AlbumDetail` |
| GET | `/albums/{id}/download.zip` | | zip of tagged files |
| GET | `/tracks` | `ListQuery` (sort: `TrackSort`) | `Page<TrackSummary>` |
| GET | `/tracks/{id}` | | `TrackDetail` |
| PATCH | `/tracks/{id}` | `TrackPatch` | `TrackDetail` |
| PATCH | `/tracks` | `BulkTrackPatch` | `TrackSummary[]` |
| DELETE | `/tracks/{id}` | `?delete_files=true` | 204 |
| DELETE | `/tracks/{id}/overrides/{field}` | | `TrackDetail` |
| POST | `/tracks/{id}/merge` | `MergeRequest` (other track ids → their sources move here) | `TrackDetail` |
| POST | `/tracks/{id}/split` | `SplitSourcesRequest` | `TrackDetail` (the new track) |
| POST | `/sources/{id}/move` | `MoveSourceRequest` | 204 |
| POST | `/sources/{id}/prefer` | | 204 (pin as preferred source) |
| DELETE | `/sources/{id}` | | 204 (deletes object when no longer referenced) |
| PUT | `/{artists,albums,tracks}/{id}/rating` | `SetRating` | 204 |
| PUT | `/{artists,albums,tracks}/{id}/loved` | `SetLoved` | 204 |
| PUT | `/{artists,albums,tracks}/{id}/tags` | `SetTags` | `TagRef[]` |
| PUT | `/{artists,albums,tracks}/{id}/genres` | `SetGenres` | `GenreWeight[]` |
| POST | `/{artists,albums,tracks}/{id}/links` | `AddLink` | `ExternalLink[]` |
| GET | `/library/duplicates` | | `DuplicateGroup[]` |

## Genres & tags

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/genres` | | `GenreNode[]` (flat; build tree from `parent_id`) |
| GET | `/genres/{id}` | | `GenreDetail` |
| POST | `/genres` | `CreateGenre` | `GenreNode` |
| PATCH | `/genres/{id}` | `UpdateGenre` | `GenreNode` |
| GET | `/tags` | | `Tag[]` |
| POST | `/tags` | `CreateTag` | `Tag` |
| GET | `/tags/{id}` | | `TagDetail` |
| PATCH | `/tags/{id}` | `UpdateTag` | `Tag` |
| DELETE | `/tags/{id}` | | 204 |

## Browse, stats, history

| Method | Path | Query | Response |
|---|---|---|---|
| GET | `/browse/home` | | `HomeFeed` |
| GET | `/browse/recently-added` | `?limit&cursor` | `Page<AlbumSummary>` |
| GET | `/browse/random-albums` | `?limit&seed` | `AlbumSummary[]` |
| GET | `/browse/recent` | `?limit` | `RecentContext[]` |
| GET | `/stats/top-tracks` | `StatsQuery` | `TopTrack[]` |
| GET | `/stats/top-albums` | `StatsQuery` | `TopAlbum[]` |
| GET | `/stats/top-artists` | `StatsQuery` | `TopArtist[]` |
| GET | `/stats/overview` | `StatsQuery` | `ListeningOverview` |
| GET | `/plays` | `?limit&cursor` | `Page<PlayHistoryItem>` |
| POST | `/plays` | `ReportPlays` | `ReportPlaysResult` |

## Search

| Method | Path | Query | Response |
|---|---|---|---|
| GET | `/search` | `SearchQuery` | `SearchResponse` |
| GET | `/search/suggest` | `?q&limit` | `Suggestion[]` |
| GET | `/remote/search` | `RemoteSearchQuery` | `RemoteSearchResponse` |
| GET | `/remote/{provider}/albums/{id}` | (`id` url-encoded) | `RemoteAlbum` |
| GET | `/remote/{provider}/artists/{id}` | | `RemoteArtistDetail` |
| POST | `/remote/resolve/track` | `ResolveTrackRequest` | `ResolvedTrack[]` |
| POST | `/remote/resolve/album` | `ResolveAlbumRequest` | `ResolvedAlbum[]` |
| POST | `/remote/parse-url` | `AcquireUrlRequest` | `RemoteAlbum` \| `RemoteTrack` preview (`{kind, album?, track?, playlist?}`) |

## Acquisition & imports

| Method | Path | Body | Response |
|---|---|---|---|
| POST | `/acquire` | `AcquireRequest` | `JobRef` |
| POST | `/acquire/url` | `AcquireUrlRequest` | `JobRef` |
| POST | `/acquire/discography` | `AcquireDiscographyRequest` | `JobRef` |
| POST | `/imports/upload` | `multipart/form-data` (`files[]`, keep relative paths in filename) | `UploadResult` |
| GET | `/imports/folders` | `?path` | `FolderListing` |
| POST | `/imports/folder` | `FolderImportRequest` | `JobRef` |
| POST | `/imports/jellyfin/connect` | `JellyfinConnect` | `JellyfinServerInfo` |
| POST | `/imports/jellyfin` | `JellyfinImportRequest` | `JobRef` |
| POST | `/imports/bandcamp-collection` | | `JobRef` (needs Bandcamp cookie) |
| POST | `/exports/folder` | `ExportRequest` | `JobRef` |

## Jobs

| Method | Path | Query/Body | Response |
|---|---|---|---|
| GET | `/jobs` | `JobsQuery` | `Page<Job>` |
| GET | `/jobs/{id}` | | `Job` |
| GET | `/jobs/{id}/children` | | `Job[]` |
| POST | `/jobs/{id}/cancel` | | 204 |
| POST | `/jobs/{id}/retry` | | `Job` |
| DELETE | `/jobs/finished` | | 204 (clear done/failed/cancelled) |

## Metadata review

| Method | Path | Response |
|---|---|---|
| GET | `/metadata/review` | `ReviewItem[]` |
| POST | `/metadata/identify-all` | `JobRef` (queue identification for all pending/unmatched) |

## Playlists

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/playlists` | | `PlaylistSummary[]` |
| POST | `/playlists` | `CreatePlaylist` | `PlaylistDetail` |
| GET | `/playlists/{id}` | | `PlaylistDetail` (smart playlists evaluated) |
| PATCH | `/playlists/{id}` | `UpdatePlaylist` | `PlaylistDetail` |
| DELETE | `/playlists/{id}` | | 204 |
| POST | `/playlists/{id}/items` | `AddPlaylistItems` | `PlaylistDetail` |
| POST | `/playlists/{id}/items/move` | `MovePlaylistItems` | `PlaylistDetail` |
| POST | `/playlists/{id}/items/remove` | `RemovePlaylistItems` | `PlaylistDetail` |
| POST | `/playlists/{id}/regenerate` | | `PlaylistDetail` (radio playlists) |
| POST | `/playlists/import` | `ImportPlaylistRequest` | `JobRef` |

## Radio & recommendations

| Method | Path | Body | Response |
|---|---|---|---|
| POST | `/radio` | `RadioRequest` | `RadioResponse` |
| GET | `/radio/presets` | | `{ preset: RadioPreset, weights: RadioWeights }[]` |
| GET | `/recommendations/mixes` | | `MixSummary[]` |
| GET | `/recommendations/artists` | | `SimilarArtist[]` (not in library, aggregated over your top artists) |

## Media (accept `?token=`)

| Method | Path | Query | Response |
|---|---|---|---|
| GET | `/media/tracks/{id}/stream` | `StreamQuery` | audio bytes (Range supported) |
| GET | `/media/tracks/{id}/playback` | `StreamQuery` | `PlaybackInfo` |
| GET | `/media/tracks/{id}/download` | `?quality` | audio bytes with `Content-Disposition`, `ETag` (offline) |
| GET | `/media/remote/{provider}/{id}/stream` | | proxied audio (Range supported) |
| GET | `/media/art/{hash}` | `?size=64\|128\|256\|512\|1024` | image (webp/jpeg), immutable cache headers |
| GET | `/media/remote-art` | `?url` | proxied external artwork (cached) |

## Sync & devices

| Method | Path | Body/Query | Response |
|---|---|---|---|
| GET | `/sync/status` | | `SyncStatus` |
| GET | `/sync/changes` | `ChangesQuery` | `ChangesResponse` |
| POST | `/sync/push` | `PushRequest` | `PushResponse` |
| GET | `/sync/pins` | | `PinsResponse` (this device) |
| PUT | `/sync/pins` | `SetPins` | `PinsResponse` |
| GET | `/sessions` | | `SessionInfo[]` (all devices with state) |
| GET | `/sessions/{device_id}` | | `SessionInfo` |
| PUT | `/sessions/me` | `PlaybackState` | 204 (HTTP alternative to the websocket `state` message) |
| POST | `/sessions/{device_id}/command` | `CommandRequest` | 204 |
| GET | `/ws` | websocket | `ServerMessage` ⇄ `ClientMessage` |

## Settings & integrations

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/settings` | | `Settings` |
| PATCH | `/settings` | `SettingsPatch` | `Settings` |
| POST | `/integrations/{name}/test` | | `StatusMessage` (`spotify`, `soundcloud`, `bandcamp`, `youtube`, `lastfm`, `acoustid`, `discogs`, `rym`, `musicbrainz`, `ytdlp`) |
| GET | `/integrations/lastfm/auth-url` | | `AuthUrl` |
| GET | `/integrations/lastfm/callback?token=` | (browser redirect target) | redirects to `/settings/integrations` |
| POST | `/integrations/lastfm/disconnect` | | 204 |
| POST | `/integrations/lastfm/sync` | | `JobRef` (loved tracks two-way + scrobble backlog) |
| POST | `/integrations/ytdlp/update` | | `StatusMessage` |

## Admin

| Method | Path | Response |
|---|---|---|
| POST | `/admin/reindex` | `JobRef` (rebuild search index) |
| POST | `/admin/backup` | `StatusMessage` |
| GET | `/admin/backups` | `{ key, size, created_at }[]` |
| POST | `/admin/rescan-quality` | `JobRef` |

Health (no auth, outside `/api/v1`): `GET /healthz` (liveness), `GET /readyz` (DB + storage).
