// The same album on other providers, and which of their tracks are which of ours. Used to play an
// album's missing tracks straight from a streaming source, and to merge one album's sources.
import { useQueries, useQuery } from "@tanstack/react-query";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { MissingTrack, RemoteAlbum, RemoteProvider, RemoteTrack, ResolvedAlbum, TrackSummary } from "@/api/types";
import { normalizeTitle, PROVIDER_RANK } from "./remoteGroup";

/** Same threshold the server uses for a confident match (`matcher::CONFIDENT`). */
export const CONFIDENT = 0.72;
/** How many other sources of an album are fetched in full. */
const MAX_SOURCES = 3;
/** Two durations further apart than this are different recordings. */
const DURATION_TOLERANCE_MS = 10_000;

/** A track of ours to find in another tracklist. */
export interface TrackSlot {
  title: string;
  disc?: number | null;
  track?: number | null;
  durationMs?: number | null;
}

const durationsAgree = (a?: number | null, b?: number | null) => a == null || b == null || Math.abs(a - b) <= DURATION_TOLERANCE_MS;

/**
 * For each slot, the track in `tracks` that is the same song, or null. Titles are compared after
 * normalisation (case, punctuation, "(Official Video)"…), with durations that must agree when both
 * are known. A slot without a title match takes the track at the same disc/track position, but
 * only when both durations are known and agree. Each track is used at most once.
 */
export function alignTracks(slots: TrackSlot[], tracks: RemoteTrack[]): (RemoteTrack | null)[] {
  const used = new Set<number>();
  const key = (t: RemoteTrack) => {
    let title = normalizeTitle(t.title);
    const artist = normalizeTitle(t.artists[0] ?? t.artist);
    if (artist && title.startsWith(`${artist} `)) title = title.slice(artist.length + 1);
    return title;
  };
  const keys = tracks.map(key);
  const out = slots.map((s) => {
    const want = normalizeTitle(s.title);
    const i = keys.findIndex((k, j) => !used.has(j) && k === want && durationsAgree(s.durationMs, tracks[j].duration_ms));
    if (i < 0) return null;
    used.add(i);
    return tracks[i];
  });
  return out.map((hit, n) => {
    if (hit) return hit;
    const s = slots[n];
    if (s.track == null || s.durationMs == null) return null;
    const i = tracks.findIndex(
      (t, j) =>
        !used.has(j) &&
        t.track_number === s.track &&
        (t.disc_number ?? 1) === (s.disc ?? 1) &&
        t.duration_ms != null &&
        durationsAgree(s.durationMs, t.duration_ms),
    );
    if (i < 0) return null;
    used.add(i);
    return tracks[i];
  });
}

/** Confident matches that can be played (not Spotify), best first. */
export function playableMatches(resolved: ResolvedAlbum[], exclude?: { provider: RemoteProvider; id: string }): ResolvedAlbum[] {
  return resolved
    .filter((r) => r.album.provider !== "spotify" && r.score >= CONFIDENT)
    .filter((r) => !(exclude && r.album.provider === exclude.provider && r.album.id === exclude.id))
    .sort((a, b) => b.score - a.score || PROVIDER_RANK[a.album.provider] - PROVIDER_RANK[b.album.provider]);
}

/** The first streamable track among `candidates`, in the given order. */
export function firstStreamable(candidates: (RemoteTrack | null | undefined)[]): RemoteTrack | null {
  return candidates.find((t): t is RemoteTrack => !!t?.streamable) ?? null;
}

export interface AlbumQuery {
  title: string;
  artist: string;
  year?: number | null;
  trackCount?: number | null;
}

export interface AlbumSource {
  album: RemoteAlbum;
  score: number;
  reasons: string[];
}

/**
 * The album on other providers with full tracklists, best match first. `exclude` leaves out the
 * album being viewed. Loads nothing until `enabled`.
 */
export function useAlbumSources(q: AlbumQuery, enabled: boolean, exclude?: { provider: RemoteProvider; id: string }): { sources: AlbumSource[]; pending: boolean } {
  const resolve = useQuery({
    queryKey: ["resolve-album", q.title, q.artist, q.year ?? null, q.trackCount ?? null],
    queryFn: () =>
      api.remote.resolveAlbum({
        title: q.title,
        artist: q.artist,
        ...(q.year ? { year: q.year } : {}),
        ...(q.trackCount ? { track_count: q.trackCount } : {}),
      }),
    enabled: enabled && !!q.title && !!q.artist,
    staleTime: 10 * 60_000,
  });
  const top = playableMatches(resolve.data ?? [], exclude).slice(0, MAX_SOURCES);
  const full = useQueries({
    queries: top.map((r) => ({
      queryKey: qk.remoteAlbum(r.album.provider, r.album.id),
      queryFn: () => api.remote.album(r.album.provider, r.album.id),
      enabled: r.album.tracks.length === 0,
      staleTime: 10 * 60_000,
    })),
  });
  const sources = top.map((r, i) => ({ album: r.album.tracks.length ? r.album : (full[i]?.data ?? r.album), score: r.score, reasons: r.reasons }));
  return {
    sources: sources.filter((s) => s.album.tracks.length > 0),
    pending: enabled && (resolve.isPending || full.some((f, i) => top[i].album.tracks.length === 0 && f.isPending)),
  };
}

export interface AlbumItem {
  lib?: TrackSummary;
  remote?: RemoteTrack;
}

/** Library tracks and streamable missing tracks in disc/track order (library order breaks ties). */
export function albumOrder(tracks: TrackSummary[], missing: MissingTrack[], streams: (RemoteTrack | null)[]): AlbumItem[] {
  const items = [
    ...tracks.map((t, i) => ({ disc: t.disc_number, track: t.track_number ?? Number.MAX_SAFE_INTEGER, n: i, item: { lib: t } as AlbumItem })),
    ...missing.flatMap((m, i) => {
      const remote = streams[i];
      return remote ? [{ disc: m.disc_number, track: m.track_number, n: tracks.length + i, item: { remote } as AlbumItem }] : [];
    }),
  ];
  items.sort((a, b) => a.disc - b.disc || a.track - b.track || a.n - b.n);
  return items.map((x) => x.item);
}
