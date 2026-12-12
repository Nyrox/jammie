// Collapse the same song / album found on several providers into one result.
import type { RemoteAlbum, RemoteProvider, RemoteTrack } from "@/api/types";

// Bracketed parts of a title: "(Official Video)", "[HD]", "【MV】".
const BRACKETED = /[([{【][^)\]}】]*[)\]}】]/gu;
// Whole words only (letters/digits around a keyword don't count): "hd" must not match the end of
// "sheshsheshsehsehd", nor "mv" the start of "Mvula".
const word = (alts: string) => new RegExp(`(?<![\\p{L}\\p{N}])(?:${alts})(?![\\p{L}\\p{N}])`, "iu");
const NOISE_WORD = word("official|video|audio|lyrics?|visuali[sz]er|hd|hq|4k|mv|m/v|full album|explicit|topic");
// A bracket naming another version is part of the title even next to a noise word:
// "(Official Remix)" is not the original song.
const VERSION_WORD = word("remix|mix|edit|live|cover|acoustic|instrumental|version|rework|bootleg|flip|vip|demo|sped up|slowed|nightcore|reverb");

export function normalizeTitle(s: string): string {
  return s
    .normalize("NFKC")
    .toLocaleLowerCase()
    .replace(BRACKETED, (b) => (NOISE_WORD.test(b) && !VERSION_WORD.test(b) ? " " : b))
    .replace(/\s+-\s+topic$/u, "")
    .replace(/vevo$/u, "")
    .replace(/[\p{P}\p{S}]+/gu, " ")
    .replace(/\s+/gu, " ")
    .trim();
}

/** Lower is better: streamable sources first, then this provider order. */
export const PROVIDER_RANK: Record<RemoteProvider, number> = { bandcamp: 0, soundcloud: 1, youtube: 2, spotify: 3 };

export interface TrackGroup {
  key: string;
  primary: RemoteTrack;
  all: RemoteTrack[];
}

function trackKey(t: RemoteTrack): string {
  // YouTube uploads often put "Artist - Title" in the title with a channel as artist.
  let title = normalizeTitle(t.title);
  const artist = normalizeTitle(t.artists[0] ?? t.artist);
  if (artist && title.startsWith(artist + " ")) title = title.slice(artist.length + 1);
  return `${artist}\u0000${title}`;
}

export function groupTracks(tracks: RemoteTrack[], toleranceMs = 4000): TrackGroup[] {
  const groups: TrackGroup[] = [];
  const byKey = new Map<string, TrackGroup[]>();
  for (const t of tracks) {
    const key = trackKey(t);
    const candidates = byKey.get(key) ?? [];
    const g = candidates.find(
      (c) => c.primary.duration_ms == null || t.duration_ms == null || Math.abs(c.primary.duration_ms - t.duration_ms) <= toleranceMs,
    );
    if (g) g.all.push(t);
    else {
      const ng = { key: `${key}\u0000${groups.length}`, primary: t, all: [t] };
      groups.push(ng);
      byKey.set(key, [...candidates, ng]);
    }
  }
  for (const g of groups) {
    g.all.sort((a, b) => Number(b.streamable) - Number(a.streamable) || PROVIDER_RANK[a.provider] - PROVIDER_RANK[b.provider]);
    g.primary = g.all.find((t) => t.library_track_id) ?? g.all[0];
  }
  return groups;
}

export interface AlbumGroup {
  key: string;
  primary: RemoteAlbum;
  all: RemoteAlbum[];
}

export function groupAlbums(albums: RemoteAlbum[]): AlbumGroup[] {
  const map = new Map<string, AlbumGroup>();
  for (const a of albums) {
    const key = `${normalizeTitle(a.artist)}\u0000${normalizeTitle(a.title)}`;
    const g = map.get(key);
    if (g) g.all.push(a);
    else map.set(key, { key, primary: a, all: [a] });
  }
  const out = [...map.values()];
  for (const g of out) {
    g.all.sort((a, b) => PROVIDER_RANK[a.provider] - PROVIDER_RANK[b.provider]);
    g.primary = g.all.find((a) => a.library_album_id) ?? g.all[0];
  }
  return out;
}
