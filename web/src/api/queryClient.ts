import { QueryClient } from "@tanstack/react-query";
import { ApiRequestError } from "./client";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 30_000,
      gcTime: 10 * 60_000,
      refetchOnWindowFocus: false,
      retry: (count, err) => {
        // Client errors won't fix themselves; only timeouts and rate limits are worth retrying.
        if (err instanceof ApiRequestError && err.status >= 400 && err.status < 500 && err.status !== 408 && err.status !== 429)
          return false;
        return count < 2;
      },
    },
  },
});

/** Query key roots. Every key starts with one of these so invalidation can be coarse. */
export const qk = {
  server: ["server"] as const,
  me: ["me"] as const,
  home: ["home"] as const,
  libraryStats: ["library-stats"] as const,
  artists: (p: object) => ["artists", p] as const,
  artistLetters: (p: object) => ["artists", "letters", p] as const,
  artist: (id: string) => ["artist", id] as const,
  artistTracks: (id: string, p: object) => ["artist", id, "tracks", p] as const,
  artistSimilar: (id: string) => ["artist", id, "similar"] as const,
  discography: (id: string) => ["artist", id, "discography"] as const,
  albums: (p: object) => ["albums", p] as const,
  albumLetters: (p: object) => ["albums", "letters", p] as const,
  album: (id: string) => ["album", id] as const,
  albumCovers: (id: string) => ["album", id, "covers"] as const,
  tracks: (p: object) => ["tracks", p] as const,
  track: (id: string) => ["track", id] as const,
  genres: ["genres"] as const,
  genre: (id: string) => ["genre", id] as const,
  tags: ["tags"] as const,
  tag: (id: string) => ["tag", id] as const,
  playlists: ["playlists"] as const,
  playlist: (id: string) => ["playlist", id] as const,
  search: (q: string, types?: string) => ["search", q, types ?? ""] as const,
  suggest: (q: string) => ["search", "suggest", q] as const,
  remoteSearch: (q: string, providers: string, kinds: string) => ["remote-search", q, providers, kinds] as const,
  remoteAlbum: (p: string, id: string) => ["remote", p, "album", id] as const,
  remoteArtist: (p: string, id: string) => ["remote", p, "artist", id] as const,
  stats: (kind: string, p: object) => ["stats", kind, p] as const,
  plays: ["plays"] as const,
  recent: ["recent"] as const,
  jobs: (p: object) => ["jobs", p] as const,
  jobChildren: (id: string) => ["jobs", "children", id] as const,
  review: ["review"] as const,
  duplicates: ["duplicates"] as const,
  settings: ["settings"] as const,
  devices: ["devices"] as const,
  sessions: ["sessions"] as const,
  mixes: ["mixes"] as const,
  recArtists: ["rec-artists"] as const,
  missing: ["rec-missing"] as const,
  discoverSongs: (list: "missing" | "new") => ["rec-songs", list] as const,
  presets: ["radio-presets"] as const,
  pins: ["pins"] as const,
  backups: ["backups"] as const,
  folders: (path: string) => ["folders", path] as const,
};

const ENTITY_ROOTS: Record<string, string[]> = {
  artist: ["artists", "artist", "home", "search", "genre", "tag", "library-stats"],
  // Online lists mark what the library has: refresh them too.
  album: ["albums", "album", "artist", "home", "search", "genre", "tag", "library-stats", "review", "duplicates", "remote", "remote-search", "parse-url"],
  track: ["tracks", "track", "album", "artist", "home", "search", "playlist", "stats", "library-stats", "tag", "remote", "remote-search", "parse-url", "rec-songs", "rec-missing"],
  playlist: ["playlists", "playlist", "search", "home"],
  tag: ["tags", "tag", "search"],
  genre: ["genres", "genre"],
};

/** Invalidate every query that may show the given entity kinds. */
export function invalidateEntities(entities: string[]): void {
  const roots = new Set<string>();
  for (const e of entities.length ? entities : Object.keys(ENTITY_ROOTS)) {
    for (const r of ENTITY_ROOTS[e] ?? []) roots.add(r);
  }
  for (const r of roots) void queryClient.invalidateQueries({ queryKey: [r] });
}
