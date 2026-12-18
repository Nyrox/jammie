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

const words = (s: string) => normalizeTitle(s).split(" ").filter(Boolean);

/**
 * How well a result matches a search: every searched word found (the last may be a prefix,
 * mid-typing) counts most, then few title words beyond those searched, then an exact match.
 * About 0 (nothing in common) to 4.5 (exactly what was typed).
 */
export function relevance(q: string, title: string, artist: string): number {
  const qw = words(q);
  if (qw.length === 0) return 0;
  const tw = words(title);
  const aw = words(artist);
  const have = new Set([...tw, ...aw]);
  const found = qw.filter((w, i) => have.has(w) || (i === qw.length - 1 && [...have].some((h) => h.startsWith(w)))).length;
  const searched = new Set(qw);
  const artistWords = new Set(aw);
  // YouTube titles often repeat the artist ("Artist - Song"): those words aren't extra.
  const extra = tw.filter((w) => !searched.has(w) && !artistWords.has(w)).length;
  const precision = tw.length ? 1 - extra / tw.length : 0;
  const nq = qw.join(" ");
  const nt = tw.join(" ");
  const na = aw.join(" ");
  const exact = nt === nq || `${na} ${nt}` === nq || `${nt} ${na}` === nq ? 1.5 : nt.includes(nq) ? 0.5 : 0;
  return (2 * found) / qw.length + precision + exact;
}

/** Best match first; equally good ones keep the providers' order. */
function byRelevance<T>(items: T[], score: (x: T) => number): T[] {
  return items
    .map((x, i) => ({ x, i, s: score(x) }))
    .sort((a, b) => b.s - a.s || a.i - b.i)
    .map((e) => e.x);
}

export function rankTracks(groups: TrackGroup[], q: string): TrackGroup[] {
  // A song on several providers is a little more likely the one meant.
  return byRelevance(groups, (g) => Math.max(...g.all.map((t) => relevance(q, t.title, t.artist))) + Math.min(g.all.length - 1, 3) * 0.05);
}

export function rankAlbums(groups: AlbumGroup[], q: string): AlbumGroup[] {
  return byRelevance(groups, (g) => Math.max(...g.all.map((a) => relevance(q, a.title, a.artist))) + Math.min(g.all.length - 1, 3) * 0.05);
}

export function rankArtists<T extends { name: string }>(artists: T[], q: string): T[] {
  return byRelevance(artists, (a) => relevance(q, a.name, ""));
}
