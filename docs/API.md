# Jammie HTTP API (v1)

All request/response bodies are JSON types from `crates/jammie-api` (TypeScript: `web/src/api/gen/*.ts`).
The machine-readable OpenAPI document is served at `/api/v1/openapi.json`.

* Base path: `/api/v1`
* Auth: `Authorization: Bearer <token>` **or** cookie `jammie_session=<token>` (set by login/setup).
  Media endpoints (`/media/...`) additionally accept `?token=<token>`.
* Errors: non-2xx with `ApiError` body `{ "error": { "code", "message" } }`. Codes: `not_found`,
  `invalid`, `conflict`, `unauthorized` (401, Jammie session only), `upstream_unauthorized` (422, a third
  party rejected credentials), `forbidden`, `not_configured`, `upstream`, `rate_limited`, `internal`.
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
| POST | `/integrations/jellyfin/quick-connect` | `QuickConnectStart` | `QuickConnectSession` (code to approve in Jellyfin) |
| GET | `/integrations/jellyfin/quick-connect/{id}` | | `QuickConnectStatus` (poll every ~2 s; once `authorized`, pass `access_token` as `JellyfinConnect.api_key`) |
| POST | `/imports/jellyfin` | `JellyfinImportRequest` | `JobRef` |
| POST | `/imports/bandcamp-collection` | | `JobRef` (needs Bandcamp cookie) |
| GET | `/imports/lastfm/preview?min_plays` | | `LastfmImportPreview`: the connected Last.fm user's tracks with ≥ `min_plays` plays (all time; default 10), how many are in the library, the first missing ones. Reads Last.fm only |
| POST | `/imports/lastfm` | `LastfmImportRequest` | `JobRef` (`lastfm.import_top`): each missing track's best confident match on YouTube/SoundCloud/Bandcamp (source priority order) is downloaded as a child job; tracks already in the library are skipped. Result lists what wasn't found. Needs a connected Last.fm account |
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
| POST | `/metadata/review/dismiss` | `DismissReviewRequest` → `DismissReviewResult` (keep the albums' tags as they are: they become `manual` and leave the queue; `undo: true` puts dismissed albums back as `review` or `unmatched`) |
| POST | `/metadata/identify-all` | `JobRef` (queue identification again for every album that is pending, unmatched or in review; manual matches are left alone) |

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
| GET | `/recommendations/artists?limit=&offset=` | | `SimilarArtist[]` (not in library, aggregated over your 60 most played artists; pictures from Deezer, looked up once) |
| GET | `/recommendations/missing?limit=` | `MissingReleases`: releases by library artists the library doesn't have (all types; dismissed ones left out), interleaved across artists, plus how many artists' discographies have been checked |
| POST | `/recommendations/missing/sources` | `LookupSourcesRequest` → `EntrySources[]`: look up to 24 missing releases up on the streaming providers (those not looked up yet) and store the matches |
| GET | `/recommendations/missing-songs?page=` | `DiscoverSongs`: best-known songs (Last.fm) of your most played artists that you don't have, 10 artists a page (up to three songs each), playable, most listened first; page 0 is kept fresh in the background (`pending` while being made, the previous list meanwhile), later pages are made when asked for |
| GET | `/recommendations/new-songs?page=` | `DiscoverSongs`: a playable song by each artist new to you, 12 artists a page, with why it was suggested; page 0 is kept fresh in the background, later pages are made when asked for |
| POST | `/recommendations/not-interested` | `NotInterested` → 204: don't recommend an artist (or, with `title`, one of its songs) again; `undo: true` takes it back |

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
| GET | `/integrations/redirect-uris` | | `RedirectUris` (what to register in each service's developer console) |
| GET | `/integrations/spotify/auth-url` | | `AuthUrl` (needs `spotify_client_id`) |
| GET | `/integrations/spotify/callback?code&state` / `?error&state` | (browser redirect target) | 303 → `/settings/integrations?spotify=…` |
| POST | `/integrations/spotify/disconnect` | | 204 |
| GET | `/integrations/lastfm/auth-url` | | `AuthUrl` |
| GET | `/integrations/lastfm/callback?state&token` | (browser redirect target) | 303 → `/settings/integrations?lastfm=…` |
| POST | `/integrations/lastfm/disconnect` | | 204 |
| POST | `/integrations/lastfm/sync` | | `JobRef` (loved tracks two-way + scrobble backlog) |
| POST | `/integrations/ytdlp/update` | | `StatusMessage` |

### Account sign-in (Spotify, Last.fm)

1. The client fetches `…/auth-url` and navigates the browser there. The server remembers a random,
   single-use `state` bound to the calling device for 10 minutes (in memory), plus the PKCE
   verifier for Spotify. Only the PKCE challenge goes through the browser.
2. The service redirects the browser to `…/callback` (a top-level GET authenticated by the
   `jammie_session` cookie). The server checks the `state`, exchanges the code (Spotify: client id
   + verifier, no secret; Last.fm: signed `auth.getSession`) and stores the tokens in the settings secret store.
3. The browser is sent to `/settings/integrations?<service>=connected`, or
   `?<service>=error&reason=<code>` with `reason` one of `not_signed_in`, `invalid_state`,
   `access_denied`, `provider_error`, `missing_code`, `not_configured`, `exchange_failed`,
   `account_failed`, `storage_failed`.

Callback URLs are `<origin>/api/v1/integrations/<service>/callback`, where `<origin>` is
`JAMMIE_PUBLIC_URL` if set, else the request's host (`X-Forwarded-Host`/`-Proto` aware). Tokens are
never returned: `Settings.integrations.spotify.account` (`ConnectedAccount`) carries
the account name, connection time and access-token expiry. Access tokens are refreshed
automatically; a refresh token the service rejects (`invalid_grant`, e.g. access revoked)
disconnects the account. Changing the client id also disconnects it.

SoundCloud has no sign-in flow: it works without setup (api-v2 with the client id of its web
player, read from soundcloud.com), and the user's account is connected by saving the `oauth_token`
cookie of a soundcloud.com session as `soundcloud_oauth_token` (`PATCH /settings`).
`POST /integrations/soundcloud/test` reports whose account it is.

`PATCH /settings` normalises and checks pasted values: `bandcamp_identity_cookie` accepts the
bare value, `identity=…` or a whole `Cookie:` header; `youtube_cookies` must be a Netscape
cookies.txt and only youtube.com/google.com cookies are kept; Discogs and AcoustID keys and RYM
cookies are sanity-checked (`400 invalid` otherwise).

## Visualizer

MilkDrop presets for the web client's visualizer, from projectM's "Cream of the Crop" pack at a
pinned commit. The server fetches them from GitHub on first use (or from `JAMMIE_MILKDROP_URL`, see
DEPLOYMENT.md) and caches them on disk. Upstream failures answer `502` (`code: upstream`).

| Method | Path | Query | Response |
|---|---|---|---|
| GET | `/visualizer/presets` | | `PresetIndex`: `{ source_url, commit, presets: string[] }`, paths like `Fractal/Nested Circle/Name.milk`, sorted; transition presets excluded |
| GET | `/visualizer/preset` | `?path` (from the index) | the `.milk` file, `text/plain; charset=windows-1252`; `404` for paths not in the index |
| GET | `/visualizer/license` | | the pack's license note (Markdown source as `text/plain`) |

## Admin

| Method | Path | Response |
|---|---|---|
| POST | `/admin/reindex` | `JobRef` (rebuild search index) |
| POST | `/admin/backup` | `StatusMessage` |
| GET | `/admin/backups` | `{ key, size, created_at }[]` |
| POST | `/admin/rescan-quality` | `JobRef` |

Health (no auth, outside `/api/v1`): `GET /healthz` (liveness), `GET /readyz` (DB + storage).
