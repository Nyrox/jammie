// Pure helpers for endless mode: what to seed the next radio batch with, and which of its
// tracks are actually new to the queue.
import type { PlayContext, QueueEntry, RadioTrack, Seed, SeedKind, TrackSummary, SongRef } from "@/api/types";

/** Top the queue up once fewer than this many entries are left after the current one. */
export const LOW_WATER = 5;
/** Tracks requested per top-up. */
export const BATCH = 25;

const SEED_KINDS: readonly string[] = ["artist", "album", "track", "genre", "tag", "playlist"] satisfies SeedKind[];

/** Radio context ids are `kind:id` seeds joined by commas (see `startRadio`). */
export function seedsId(seeds: Seed[]): string {
  return seeds.map((s) => `${s.kind}:${s.id}`).join(",");
}

/** Seeds implied by what the queue was started from: the radio's own seeds, or the album,
 *  artist, playlist, genre or tag that was played. */
export function contextSeeds(ctx: PlayContext | null): Seed[] {
  if (!ctx?.id) return [];
  if (ctx.kind === "radio") {
    return ctx.id.split(",").flatMap((part) => {
      const i = part.indexOf(":");
      const kind = part.slice(0, i);
      const id = part.slice(i + 1);
      return i > 0 && id && SEED_KINDS.includes(kind) ? [{ kind: kind as SeedKind, id }] : [];
    });
  }
  return SEED_KINDS.includes(ctx.kind) ? [{ kind: ctx.kind as SeedKind, id: ctx.id }] : [];
}

export function libraryId(e: QueueEntry): string | null {
  return e.track_id ?? e.remote?.library_track_id ?? null;
}

/** The latest `n` songs in the queue (library or online), for song-to-song similarity. */
export function recentSongs(items: QueueEntry[], tracks: Record<string, TrackSummary>, n = 3): SongRef[] {
  const out: SongRef[] = [];
  for (let i = items.length - 1; i >= 0 && out.length < n; i--) {
    const e = items[i];
    const t = e.track_id ? tracks[e.track_id] : undefined;
    const song = t ? { title: t.title, artist: t.artists[0]?.name ?? t.artist_credit } : e.remote ? { title: e.remote.title, artist: e.remote.artist } : null;
    if (song && !out.some((x) => x.title === song.title && x.artist === song.artist)) out.push(song);
  }
  return out;
}

/** The latest `n` distinct library tracks in the queue, as track seeds. */
export function recentSeeds(items: QueueEntry[], n = 5): Seed[] {
  const out: string[] = [];
  for (let i = items.length - 1; i >= 0 && out.length < n; i--) {
    const id = libraryId(items[i]);
    if (id && !out.includes(id)) out.push(id);
  }
  return out.map((id) => ({ kind: "track", id }));
}

const VERSION_WORDS = /\b(remaster(ed)?|version|mono|stereo|edit|live|deluxe|bonus|mix|demo|acoustic|feat\.?|ft\.?|featuring|with)\b/i;

function fold(s: string): string {
  return s
    .normalize("NFKD")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "");
}

/** Loose identity of a song across sources: main artist + title without version notes
 *  ("(Remastered 2011)", " - Live", "(feat. …)"). */
export function songKey(title: string, artist: string): string {
  const t = title
    .replace(/\s*[([{]([^)\]}]*)[)\]}]/g, (m, inner: string) => (VERSION_WORDS.test(inner) ? "" : m))
    .replace(/\s+[-–—]\s+(.*)$/, (m, rest: string) => (VERSION_WORDS.test(rest) ? "" : m));
  return `${fold(artist)}|${fold(t) || fold(title)}`;
}

function trackSongKey(t: TrackSummary): string {
  return songKey(t.title, t.artists[0]?.name ?? t.artist_credit);
}

/** Everything endless mode must not add again. */
export interface Known {
  /** Library track ids. */
  ids: Set<string>;
  /** Library song groups (other versions of the same song). */
  groups: Set<string>;
  /** `provider:id` of remote tracks. */
  remotes: Set<string>;
  songs: Set<string>;
}

export function emptyKnown(): Known {
  return { ids: new Set(), groups: new Set(), remotes: new Set(), songs: new Set() };
}

function addTrack(k: Known, t: TrackSummary) {
  k.ids.add(t.id);
  k.groups.add(t.song_group);
  k.songs.add(trackSongKey(t));
}

function addRemote(k: Known, r: NonNullable<QueueEntry["remote"]>) {
  k.remotes.add(`${r.provider}:${r.id}`);
  if (r.library_track_id) k.ids.add(r.library_track_id);
  k.songs.add(songKey(r.title, r.artists[0] ?? r.artist));
}

/** What the queue already holds (played entries included). */
export function knownFrom(items: QueueEntry[], tracks: Record<string, TrackSummary>, base: Known = emptyKnown()): Known {
  const k: Known = { ids: new Set(base.ids), groups: new Set(base.groups), remotes: new Set(base.remotes), songs: new Set(base.songs) };
  for (const e of items) {
    if (e.track_id) {
      k.ids.add(e.track_id);
      const t = tracks[e.track_id];
      if (t) addTrack(k, t);
    } else if (e.remote) addRemote(k, e.remote);
  }
  return k;
}

/** Radio tracks that are new: not queued before, not another version of something queued,
 *  and not duplicated within the batch. Adds what it keeps to `known`. */
export function freshTracks(tracks: RadioTrack[], known: Known): RadioTrack[] {
  const out: RadioTrack[] = [];
  for (const rt of tracks) {
    if (rt.track) {
      const t = rt.track;
      if (known.ids.has(t.id) || known.groups.has(t.song_group) || known.songs.has(trackSongKey(t))) continue;
      addTrack(known, t);
      out.push(rt);
    } else if (rt.remote) {
      const r = rt.remote;
      if (!r.streamable) continue;
      if (known.remotes.has(`${r.provider}:${r.id}`)) continue;
      if (r.library_track_id && known.ids.has(r.library_track_id)) continue;
      if (known.songs.has(songKey(r.title, r.artists[0] ?? r.artist))) continue;
      addRemote(known, r);
      out.push(rt);
    }
  }
  return out;
}
