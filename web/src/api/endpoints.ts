// Typed wrappers for every endpoint in docs/API.md.
import { API_BASE, http, request } from "./client";
import { authToken } from "@/lib/native";
import type * as T from "./types";

const enc = encodeURIComponent;

export type EntityPath = "artists" | "albums" | "tracks";
export const entityPath = (e: "artist" | "album" | "track"): EntityPath =>
  e === "artist" ? "artists" : e === "album" ? "albums" : "tracks";

export interface PresetWeights {
  preset: T.RadioPreset;
  weights: T.RadioWeights;
}

export interface BackupEntry {
  key: string;
  size: number;
  created_at: number;
}

/** `/remote/parse-url` preview. */
export interface ParsedUrlPreview {
  kind: "track" | "album" | "artist" | "playlist";
  track?: T.RemoteTrack | null;
  album?: T.RemoteAlbum | null;
  artist?: T.RemoteArtistDetail | null;
  playlist?: { title: string; tracks: T.RemoteTrack[]; artwork_url?: string | null; url?: string } | null;
}

export const api = {
  server: {
    info: () => http.get<T.ServerInfo>("/server/info", undefined, { noAuthRedirect: true }),
  },

  auth: {
    setup: (b: T.SetupRequest) => http.post<T.LoginResponse>("/auth/setup", b, { noAuthRedirect: true }),
    login: (b: T.LoginRequest) => http.post<T.LoginResponse>("/auth/login", b, { noAuthRedirect: true }),
    logout: () => http.post<void>("/auth/logout"),
    me: () => http.get<T.Me>("/auth/me", undefined, { noAuthRedirect: true }),
    changePassword: (b: T.ChangePassword) => http.put<void>("/auth/password", b),
    mediaToken: () => http.post<T.MediaToken>("/auth/media-token"),
    extensionToken: () => http.post<T.LoginResponse>("/auth/extension-token"),
  },

  devices: {
    list: () => http.get<T.Device[]>("/devices"),
    update: (id: string, b: T.UpdateDevice) => http.patch<T.Device>(`/devices/${enc(id)}`, b),
    revoke: (id: string) => http.del<void>(`/devices/${enc(id)}`),
  },

  library: {
    stats: () => http.get<T.LibraryStats>("/library/stats"),
    duplicates: () => http.get<T.DuplicateGroup[]>("/library/duplicates"),
  },

  artists: {
    list: (q: T.ListQuery) => http.get<T.Page<T.ArtistSummary>>("/artists", q),
    letters: (q: T.ListQuery) => http.get<T.LetterIndex>("/artists/letters", q),
    get: (id: string) => http.get<T.ArtistDetail>(`/artists/${enc(id)}`),
    patch: (id: string, b: T.ArtistPatch) => http.patch<T.ArtistDetail>(`/artists/${enc(id)}`, b),
    revert: (id: string, field: string) => http.del<T.ArtistDetail>(`/artists/${enc(id)}/overrides/${enc(field)}`),
    merge: (id: string, b: T.MergeRequest) => http.post<T.ArtistDetail>(`/artists/${enc(id)}/merge`, b),
    tracks: (id: string, q: T.ListQuery) => http.get<T.Page<T.TrackSummary>>(`/artists/${enc(id)}/tracks`, q),
    similar: (id: string) => http.get<T.SimilarArtists>(`/artists/${enc(id)}/similar`),
    /** The artist's page on each streaming provider (to find what the library is missing). */
    elsewhere: (id: string) => http.get<T.RemoteArtist[]>(`/artists/${enc(id)}/elsewhere`),
    discography: (id: string) => http.get<T.Discography>(`/artists/${enc(id)}/discography`),
    refreshDiscography: (id: string) => http.post<T.JobRef>(`/artists/${enc(id)}/discography/refresh`),
    dismissEntry: (id: string, entry: string) =>
      http.post<void>(`/artists/${enc(id)}/discography/${enc(entry)}/dismiss`),
    enrich: (id: string) => http.post<T.JobRef>(`/artists/${enc(id)}/enrich`),
  },

  albums: {
    list: (q: T.ListQuery) => http.get<T.Page<T.AlbumSummary>>("/albums", q),
    letters: (q: T.ListQuery) => http.get<T.LetterIndex>("/albums/letters", q),
    get: (id: string) => http.get<T.AlbumDetail>(`/albums/${enc(id)}`),
    patch: (id: string, b: T.AlbumPatch) => http.patch<T.AlbumDetail>(`/albums/${enc(id)}`, b),
    remove: (id: string, deleteFiles: boolean) => http.del<void>(`/albums/${enc(id)}`, { delete_files: deleteFiles }),
    revert: (id: string, field: string) => http.del<T.AlbumDetail>(`/albums/${enc(id)}/overrides/${enc(field)}`),
    merge: (id: string, b: T.MergeRequest) => http.post<T.AlbumDetail>(`/albums/${enc(id)}/merge`, b),
    identify: (id: string, b: T.IdentifyRequest) => http.post<T.IdentifyResponse>(`/albums/${enc(id)}/identify`, b),
    applyMatch: (id: string, b: T.ApplyMatchRequest) =>
      http.post<T.AlbumDetail>(`/albums/${enc(id)}/apply-match`, b),
    enrich: (id: string) => http.post<T.JobRef>(`/albums/${enc(id)}/enrich`),
    covers: (id: string) => http.get<T.CoverCandidate[]>(`/albums/${enc(id)}/covers`),
    uploadCover: (id: string, file: Blob) =>
      request<T.AlbumDetail>("PUT", `/albums/${enc(id)}/cover`, {
        raw: file,
        headers: { "Content-Type": file.type || "image/jpeg" },
      }),
    coverFromUrl: (id: string, b: T.SetCoverUrl) => http.post<T.AlbumDetail>(`/albums/${enc(id)}/cover/url`, b),
  },

  tracks: {
    list: (q: T.ListQuery) => http.get<T.Page<T.TrackSummary>>("/tracks", q),
    get: (id: string) => http.get<T.TrackDetail>(`/tracks/${enc(id)}`),
    patch: (id: string, b: T.TrackPatch) => http.patch<T.TrackDetail>(`/tracks/${enc(id)}`, b),
    bulkPatch: (b: T.BulkTrackPatch) => http.patch<T.TrackSummary[]>("/tracks", b),
    remove: (id: string, deleteFiles: boolean) => http.del<void>(`/tracks/${enc(id)}`, { delete_files: deleteFiles }),
    revert: (id: string, field: string) => http.del<T.TrackDetail>(`/tracks/${enc(id)}/overrides/${enc(field)}`),
    merge: (id: string, b: T.MergeRequest) => http.post<T.TrackDetail>(`/tracks/${enc(id)}/merge`, b),
    split: (id: string, b: T.SplitSourcesRequest) => http.post<T.TrackDetail>(`/tracks/${enc(id)}/split`, b),
  },

  sources: {
    move: (id: string, b: T.MoveSourceRequest) => http.post<void>(`/sources/${enc(id)}/move`, b),
    prefer: (id: string) => http.post<void>(`/sources/${enc(id)}/prefer`),
    remove: (id: string) => http.del<void>(`/sources/${enc(id)}`),
  },

  entity: {
    setRating: (p: EntityPath, id: string, b: T.SetRating) => http.put<void>(`/${p}/${enc(id)}/rating`, b),
    setLoved: (p: EntityPath, id: string, b: T.SetLoved) => http.put<void>(`/${p}/${enc(id)}/loved`, b),
    setTags: (p: EntityPath, id: string, b: T.SetTags) => http.put<T.TagRef[]>(`/${p}/${enc(id)}/tags`, b),
    setGenres: (p: EntityPath, id: string, b: T.SetGenres) =>
      http.put<T.GenreWeight[]>(`/${p}/${enc(id)}/genres`, b),
    addLink: (p: EntityPath, id: string, b: T.AddLink) => http.post<T.ExternalLink[]>(`/${p}/${enc(id)}/links`, b),
  },

  genres: {
    list: () => http.get<T.GenreNode[]>("/genres"),
    get: (id: string) => http.get<T.GenreDetail>(`/genres/${enc(id)}`),
    create: (b: T.CreateGenre) => http.post<T.GenreNode>("/genres", b),
    update: (id: string, b: T.UpdateGenre) => http.patch<T.GenreNode>(`/genres/${enc(id)}`, b),
    online: (id: string, limit: number) => http.get<T.RemoteTrack[]>(`/genres/${enc(id)}/online?limit=${limit}`),
  },

  tags: {
    list: () => http.get<T.Tag[]>("/tags"),
    create: (b: T.CreateTag) => http.post<T.Tag>("/tags", b),
    get: (id: string) => http.get<T.TagDetail>(`/tags/${enc(id)}`),
    update: (id: string, b: T.UpdateTag) => http.patch<T.Tag>(`/tags/${enc(id)}`, b),
    remove: (id: string) => http.del<void>(`/tags/${enc(id)}`),
  },

  browse: {
    home: () => http.get<T.HomeFeed>("/browse/home"),
    recentlyAdded: (q: { limit?: number; cursor?: string | null }) =>
      http.get<T.Page<T.AlbumSummary>>("/browse/recently-added", q),
    randomAlbums: (q: { limit?: number; seed?: number }) => http.get<T.AlbumSummary[]>("/browse/random-albums", q),
    recent: (limit = 20) => http.get<T.RecentContext[]>("/browse/recent", { limit }),
  },

  stats: {
    topTracks: (q: T.StatsQuery) => http.get<T.TopTrack[]>("/stats/top-tracks", q),
    topAlbums: (q: T.StatsQuery) => http.get<T.TopAlbum[]>("/stats/top-albums", q),
    topArtists: (q: T.StatsQuery) => http.get<T.TopArtist[]>("/stats/top-artists", q),
    overview: (q: T.StatsQuery) => http.get<T.ListeningOverview>("/stats/overview", q),
  },

  plays: {
    list: (q: { limit?: number; cursor?: string | null }) => http.get<T.Page<T.PlayHistoryItem>>("/plays", q),
    report: (b: T.ReportPlays) => http.post<T.ReportPlaysResult>("/plays", b),
  },

  search: {
    local: (q: T.SearchQuery, signal?: AbortSignal) => http.get<T.SearchResponse>("/search", q, { signal }),
    suggest: (q: string, limit = 8, signal?: AbortSignal) =>
      http.get<T.Suggestion[]>("/search/suggest", { q, limit }, { signal }),
  },

  lyrics: {
    get: (q: T.LyricsQuery) => http.get<T.Lyrics>("/lyrics", q),
  },

  remote: {
    search: (q: T.RemoteSearchQuery, signal?: AbortSignal) =>
      http.get<T.RemoteSearchResponse>("/remote/search", q, { signal }),
    album: (provider: T.RemoteProvider, id: string) =>
      http.get<T.RemoteAlbum>(`/remote/${provider}/albums/${enc(id)}`),
    artist: (provider: T.RemoteProvider, id: string) =>
      http.get<T.RemoteArtistDetail>(`/remote/${provider}/artists/${enc(id)}`),
    track: (provider: T.RemoteProvider, id: string) =>
      http.get<T.RemoteTrack>(`/remote/${provider}/tracks/${enc(id)}`),
    resolveTrack: (b: T.ResolveTrackRequest) => http.post<T.ResolvedTrack[]>("/remote/resolve/track", b),
    /** Best-effort: catalogue names for uploads, the library's copy, a higher-ranked source (≤ 25). */
    match: (b: T.MatchTracksRequest) => http.post<T.TrackMatch[]>("/remote/match", b),
    resolveAlbum: (b: T.ResolveAlbumRequest) => http.post<T.ResolvedAlbum[]>("/remote/resolve/album", b),
    parseUrl: (b: T.AcquireUrlRequest) => http.post<ParsedUrlPreview>("/remote/parse-url", b),
  },

  acquire: {
    item: (b: T.AcquireRequest) => http.post<T.JobRef>("/acquire", b),
    url: (b: T.AcquireUrlRequest) => http.post<T.JobRef>("/acquire/url", b),
    discography: (b: T.AcquireDiscographyRequest) => http.post<T.JobRef>("/acquire/discography", b),
  },

  imports: {
    folders: (path?: string) => http.get<T.FolderListing>("/imports/folders", { path }),
    folder: (b: T.FolderImportRequest) => http.post<T.JobRef>("/imports/folder", b),
    jellyfinConnect: (b: T.JellyfinConnect) => http.post<T.JellyfinServerInfo>("/imports/jellyfin/connect", b),
    jellyfin: (b: T.JellyfinImportRequest) => http.post<T.JobRef>("/imports/jellyfin", b),
    bandcampCollection: () => http.post<T.JobRef>("/imports/bandcamp-collection"),
    lastfmPreview: (min_plays: number, signal?: AbortSignal) => http.get<T.LastfmImportPreview>("/imports/lastfm/preview", { min_plays }, { signal }),
    lastfm: (b: T.LastfmImportRequest) => http.post<T.JobRef>("/imports/lastfm", b),
    exportFolder: (b: T.ExportRequest) => http.post<T.JobRef>("/exports/folder", b),
  },

  jobs: {
    list: (q: T.JobsQuery) => http.get<T.Page<T.Job>>("/jobs", q),
    get: (id: string) => http.get<T.Job>(`/jobs/${enc(id)}`),
    children: (id: string) => http.get<T.Job[]>(`/jobs/${enc(id)}/children`),
    cancel: (id: string) => http.post<void>(`/jobs/${enc(id)}/cancel`),
    retry: (id: string) => http.post<T.Job>(`/jobs/${enc(id)}/retry`),
    clearFinished: () => http.del<void>("/jobs/finished"),
  },

  metadata: {
    review: () => http.get<T.ReviewItem[]>("/metadata/review"),
    dismissReview: (b: T.DismissReviewRequest) => http.post<T.DismissReviewResult>("/metadata/review/dismiss", b),
    identifyAll: () => http.post<T.JobRef>("/metadata/identify-all"),
  },

  playlists: {
    list: () => http.get<T.PlaylistSummary[]>("/playlists"),
    create: (b: T.CreatePlaylist) => http.post<T.PlaylistDetail>("/playlists", b),
    get: (id: string) => http.get<T.PlaylistDetail>(`/playlists/${enc(id)}`),
    update: (id: string, b: T.UpdatePlaylist) => http.patch<T.PlaylistDetail>(`/playlists/${enc(id)}`, b),
    remove: (id: string) => http.del<void>(`/playlists/${enc(id)}`),
    addItems: (id: string, b: T.AddPlaylistItems) =>
      http.post<T.PlaylistDetail>(`/playlists/${enc(id)}/items`, b),
    moveItems: (id: string, b: T.MovePlaylistItems) =>
      http.post<T.PlaylistDetail>(`/playlists/${enc(id)}/items/move`, b),
    removeItems: (id: string, b: T.RemovePlaylistItems) =>
      http.post<T.PlaylistDetail>(`/playlists/${enc(id)}/items/remove`, b),
    regenerate: (id: string) => http.post<T.PlaylistDetail>(`/playlists/${enc(id)}/regenerate`),
    import: (b: T.ImportPlaylistRequest) => http.post<T.JobRef>("/playlists/import", b),
  },

  radio: {
    generate: (b: T.RadioRequest) => http.post<T.RadioResponse>("/radio", b),
    presets: () => http.get<PresetWeights[]>("/radio/presets"),
  },

  recommendations: {
    mixes: () => http.get<T.MixSummary[]>("/recommendations/mixes"),
    artists: (q: { limit?: number; offset?: number } = {}) => http.get<T.SimilarArtist[]>("/recommendations/artists", q),
    /** Releases by your artists that you don't have (Discover). */
    missing: (limit = 200) => http.get<T.MissingReleases>("/recommendations/missing", { limit }),
    /** Look missing releases up on the streaming providers (those not looked up yet). */
    missingSources: (entry_ids: string[]) => http.post<T.EntrySources[]>("/recommendations/missing/sources", { entry_ids }),
    /** Best-known songs by your artists that you don't have (`pending` while being made). */
    missingSongs: (page = 0) => http.get<T.DiscoverSongs>("/recommendations/missing-songs", { page }),
    /** A song by each artist new to you. */
    newSongs: (page = 0) => http.get<T.DiscoverSongs>("/recommendations/new-songs", { page }),
    /** "Don't recommend this again" for an artist or a song (`undo` takes it back). */
    notInterested: (b: T.NotInterested) => http.post<void>("/recommendations/not-interested", b),
  },

  media: {
    playback: (trackId: string, q: T.StreamQuery) =>
      http.get<T.PlaybackInfo>(`/media/tracks/${enc(trackId)}/playback`, q),
  },

  sync: {
    status: () => http.get<T.SyncStatus>("/sync/status"),
    changes: (q: T.ChangesQuery) => http.get<T.ChangesResponse>("/sync/changes", q),
    push: (b: T.PushRequest) => http.post<T.PushResponse>("/sync/push", b),
    pins: () => http.get<T.PinsResponse>("/sync/pins"),
    setPins: (b: T.SetPins) => http.put<T.PinsResponse>("/sync/pins", b),
  },

  sessions: {
    list: () => http.get<T.SessionInfo[]>("/sessions"),
    get: (deviceId: string) => http.get<T.SessionInfo>(`/sessions/${enc(deviceId)}`),
    putMine: (b: T.PlaybackState) => http.put<void>("/sessions/me", b),
    command: (deviceId: string, b: T.CommandRequest) => http.post<void>(`/sessions/${enc(deviceId)}/command`, b),
  },

  settings: {
    get: () => http.get<T.Settings>("/settings"),
    patch: (b: T.SettingsPatch) => http.patch<T.Settings>("/settings", b),
  },

  integrations: {
    test: (name: string) => http.post<T.StatusMessage>(`/integrations/${enc(name)}/test`),
    lastfmAuthUrl: () => http.get<T.AuthUrl>("/integrations/lastfm/auth-url"),
    lastfmDisconnect: () => http.post<void>("/integrations/lastfm/disconnect"),
    lastfmSync: () => http.post<T.JobRef>("/integrations/lastfm/sync"),
    ytdlpUpdate: () => http.post<T.StatusMessage>("/integrations/ytdlp/update"),
    redirectUris: () => http.get<T.RedirectUris>("/integrations/redirect-uris"),
    spotifyAuthUrl: () => http.get<T.AuthUrl>("/integrations/spotify/auth-url"),
    spotifyDisconnect: () => http.post<void>("/integrations/spotify/disconnect"),
    jellyfinQuickConnect: (b: T.QuickConnectStart) => http.post<T.QuickConnectSession>("/integrations/jellyfin/quick-connect", b),
    jellyfinQuickConnectStatus: (id: string) => http.get<T.QuickConnectStatus>(`/integrations/jellyfin/quick-connect/${enc(id)}`),
  },

  admin: {
    reindex: () => http.post<T.JobRef>("/admin/reindex"),
    backup: () => http.post<T.StatusMessage>("/admin/backup"),
    backups: () => http.get<BackupEntry[]>("/admin/backups"),
    rescanQuality: () => http.post<T.JobRef>("/admin/rescan-quality"),
  },
};

/** Upload files with progress (XHR, because fetch has no upload progress). */
export function uploadFiles(
  files: { file: File; path: string }[],
  onProgress: (loaded: number, total: number) => void,
  signal?: AbortSignal,
): Promise<T.UploadResult> {
  return new Promise((resolve, reject) => {
    const form = new FormData();
    for (const f of files) form.append("files[]", f.file, f.path);
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `${API_BASE}/imports/upload`);
    const token = authToken();
    if (token) xhr.setRequestHeader("Authorization", `Bearer ${token}`);
    else xhr.withCredentials = true;
    xhr.upload.onprogress = (e) => onProgress(e.loaded, e.total);
    xhr.onload = () => {
      if (xhr.status >= 200 && xhr.status < 300) {
        try {
          resolve(JSON.parse(xhr.responseText) as T.UploadResult);
        } catch {
          reject(new Error("Invalid server response"));
        }
      } else {
        let msg = `${xhr.status} ${xhr.statusText}`;
        try {
          msg = (JSON.parse(xhr.responseText) as T.ApiError).error.message;
        } catch {
          /* ignore */
        }
        reject(new Error(msg));
      }
    };
    xhr.onerror = () => reject(new Error("Upload failed: network error"));
    xhr.onabort = () => reject(new DOMException("Upload aborted", "AbortError"));
    signal?.addEventListener("abort", () => xhr.abort());
    xhr.send(form);
  });
}
