// What the server made out about online songs (POST /remote/match): catalogue names for bare
// uploads, the library's copy (from any source), and the same song on a higher-ranked source.
// Keyed by `provider:id`. Filled for the queue by lib/songMatch.
import { create } from "zustand";
import type { QueueEntry, RemoteTrack, TrackMatch, TrackSummary } from "@/api/types";

export const remoteKey = (t: Pick<RemoteTrack, "provider" | "id">) => `${t.provider}:${t.id}`;

interface MatchStore {
  matches: Record<string, TrackMatch>;
  /** Keys matched fully (not only against the library). */
  complete: Record<string, true>;
  /** Keys to look at again (the library changed since they were matched); old answers stay meanwhile. */
  stale: Record<string, true>;
  /** `complete`: a full match (else only the library's quick answer). */
  put(matches: TrackMatch[], complete: boolean): void;
  /** Songs changed in the library: those that weren't in it may be now (downloaded). */
  markStale(): void;
}

export const useMatches = create<MatchStore>()((set, get) => ({
  matches: {},
  complete: {},
  stale: {},
  put(list, full) {
    if (list.length === 0) return;
    const matches = { ...get().matches };
    const stale = { ...get().stale };
    const complete = { ...get().complete };
    for (const m of list) {
      const k = remoteKey(m.track);
      // A quick answer never replaces a full one.
      if (!full && complete[k]) continue;
      matches[k] = m;
      if (full) {
        complete[k] = true;
        delete stale[k];
      }
    }
    set({ matches, stale, complete });
  },
  markStale() {
    const keys = Object.entries(get().matches)
      .filter(([, m]) => !m.library)
      .map(([k]) => k);
    if (keys.length) set({ stale: Object.fromEntries(keys.map((k) => [k, true as const])) });
  },
}));

export function matchFor(t: Pick<RemoteTrack, "provider" | "id"> | null | undefined): TrackMatch | undefined {
  return t ? useMatches.getState().matches[remoteKey(t)] : undefined;
}

/** The library's copy of an online song, once matched. */
export function useLibraryCopy(t: Pick<RemoteTrack, "provider" | "id"> | null | undefined): TrackSummary | null | undefined {
  return useMatches((s) => (t ? s.matches[remoteKey(t)]?.library : undefined));
}

const DESCRIBED: (keyof RemoteTrack)[] = ["title", "artist", "album", "album_id", "artwork_url", "isrc", "year", "track_number", "disc_number", "duration_ms", "library_track_id"];

function sameDescription(a: RemoteTrack, b: RemoteTrack): boolean {
  return DESCRIBED.every((k) => a[k] === b[k]) && a.artists.join("\u0000") === b.artists.join("\u0000");
}

/** `items` with matched songs described better (same entries, same uids, same thing playing). The same array when nothing changes. */
export function withMatches(items: QueueEntry[], matches: TrackMatch[]): QueueEntry[] {
  const byKey = new Map(matches.map((m) => [remoteKey(m.track), m.track]));
  let changed = false;
  const out = items.map((e) => {
    if (!e.remote) return e;
    const t = byKey.get(remoteKey(e.remote));
    if (!t || sameDescription(e.remote, t)) return e;
    changed = true;
    const { provider, id, url, streamable } = e.remote;
    return { ...e, remote: { ...t, provider, id, url, streamable } };
  });
  return changed ? out : items;
}
