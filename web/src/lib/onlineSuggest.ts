import type { RemoteAlbum, RemoteArtist, RemoteSearchResponse, RemoteTrack } from "@/api/types";
import { PROVIDER_RANK, relevance } from "@/lib/remoteGroup";

/** One online result offered in the search bar's suggestions. */
export type OnlineSuggestion =
  | { kind: "artist"; key: string; label: string; sublabel: string | null; image: string | null; item: RemoteArtist }
  | { kind: "album"; key: string; label: string; sublabel: string | null; image: string | null; item: RemoteAlbum }
  | { kind: "track"; key: string; label: string; sublabel: string | null; image: string | null; item: RemoteTrack };

const norm = (s: string) => s.normalize("NFKC").toLocaleLowerCase().replace(/\s+/g, " ").trim();

/**
 * A few online results for the search bar: up to 2 artists, 2 albums and 3 tracks, best
 * provider first, leaving out what the library already has and the same item found on several
 * providers.
 */
export function onlineSuggestions(res: RemoteSearchResponse | undefined, max = 6, q = ""): OnlineSuggestion[] {
  if (!res) return [];
  const providers = [...res.results].sort((a, b) => PROVIDER_RANK[a.provider] - PROVIDER_RANK[b.provider]);
  const seen = new Set<string>();
  const take = <T,>(items: T[], n: number, id: (x: T) => string, keep: (x: T) => boolean): T[] => {
    const out: T[] = [];
    for (const x of items) {
      if (out.length >= n) break;
      const k = id(x);
      if (!keep(x) || seen.has(k)) continue;
      seen.add(k);
      out.push(x);
    }
    return out;
  };
  // Round-robin over providers so one provider's long list doesn't crowd out the others.
  // Then the best matches for what was typed first (ties keep that order).
  const interleave = <T,>(lists: T[][], text?: (x: T) => [string, string]): T[] => {
    const out: T[] = [];
    for (let i = 0; lists.some((l) => i < l.length); i++) for (const l of lists) if (i < l.length) out.push(l[i]);
    if (!q || !text) return out;
    return out
      .map((x, i) => ({ x, i, s: relevance(q, ...text(x)) }))
      .sort((a, b) => b.s - a.s || a.i - b.i)
      .map((e) => e.x);
  };

  const artists = take(
    interleave(providers.map((p) => p.artists), (a) => [a.name, ""]),
    2,
    (a) => `artist:${norm(a.name)}`,
    (a) => !a.library_artist_id,
  ).map<OnlineSuggestion>((a) => ({ kind: "artist", key: `${a.provider}:artist:${a.id}`, label: a.name, sublabel: null, image: a.image_url, item: a }));
  const albums = take(
    interleave(providers.map((p) => p.albums), (a) => [a.title, a.artist]),
    2,
    (a) => `album:${norm(a.artist)}:${norm(a.title)}`,
    (a) => !a.library_album_id,
  ).map<OnlineSuggestion>((a) => ({ kind: "album", key: `${a.provider}:album:${a.id}`, label: a.title, sublabel: a.artist, image: a.artwork_url, item: a }));
  const tracks = take(
    interleave(providers.map((p) => p.tracks), (t) => [t.title, t.artist]),
    3,
    (t) => `track:${norm(t.artist)}:${norm(t.title)}`,
    (t) => !t.library_track_id,
  ).map<OnlineSuggestion>((t) => ({ kind: "track", key: `${t.provider}:track:${t.id}`, label: t.title, sublabel: t.artist, image: t.artwork_url, item: t }));
  return [...artists, ...albums, ...tracks].slice(0, max);
}
