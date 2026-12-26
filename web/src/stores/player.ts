import { create } from "zustand";
import { persist, createJSONStorage } from "zustand/middleware";
import type { PlayContext, PlaybackState, QueueEntry, RemoteTrack, TrackMatch, TrackSummary } from "@/api/types";
import { withMatches } from "./matches";
import { uid } from "@/lib/ids";
import * as Q from "./queue";

export type Playable = { kind: "track"; track: TrackSummary } | { kind: "remote"; track: RemoteTrack };

export function entryFromTrack(t: TrackSummary): QueueEntry {
  return { uid: uid(), track_id: t.id, priority: false };
}

export function entryFromRemote(r: RemoteTrack): QueueEntry {
  return { uid: uid(), remote: r, priority: false };
}

export interface NowPlayingInfo {
  title: string;
  artist: string;
  album: string | null;
  cover: string | null;
  coverUrl: string | null;
  color: string | null;
  durationMs: number | null;
  trackId: string | null;
  albumId: string | null;
  artistIds: (string | null)[];
}

interface PlayerStore {
  queue: Q.QueueState;
  /** Metadata for library entries in the queue. */
  tracks: Record<string, TrackSummary>;
  context: PlayContext | null;
  /** User intent: should audio be playing. */
  playing: boolean;
  positionMs: number;
  durationMs: number;
  buffering: boolean;
  volume: number;
  muted: boolean;
  normalize: boolean;
  /** Share (0..1) of what endless mode adds that is music you don't have (streamed). */
  endlessOnline: number;
  crossfadeSec: number;
  /** Play YouTube tracks in YouTube's embedded player (instant), falling back to the server stream
   *  (yt-dlp) when a video can't be embedded. Off: always the server stream. Per browser. */
  youtubeEmbed: boolean;
  /** Seek requests consumed by the audio engine. */
  seek: { ms: number; nonce: number } | null;
  /** Incremented to restart the current entry (replay). */
  restartNonce: number;
  /** Endless mode ran off the end of the queue on this entry before it was topped up:
   *  once more arrives, playback carries on from here. */
  endlessWait: string | null;
  /** Queue entries endless mode added (by uid). */
  autoUids: string[];
  error: string | null;

  playTracks(tracks: TrackSummary[], start?: number, context?: PlayContext | null, opts?: { shuffle?: boolean }): void;
  playEntries(entries: QueueEntry[], start?: number, context?: PlayContext | null, position?: number): void;
  playRemote(tracks: RemoteTrack[], start?: number, context?: PlayContext | null): void;
  /** Replace everything around the current entry with `entries`, which play after it; the current song keeps playing where it is. */
  replaceAroundCurrent(entries: QueueEntry[], context?: PlayContext | null): void;
  enqueue(items: Playable[], mode: "next" | "end"): void;
  /** `auto`: endless mode's top-up (appended, and kept after anything queued by hand later). */
  enqueueEntries(entries: QueueEntry[], mode: "next" | "end" | "auto"): void;
  rememberTracks(tracks: TrackSummary[]): void;
  /** Matched online songs: their queue entries take the better descriptions (same uids, same thing playing). */
  applyMatches(matches: TrackMatch[]): void;
  removeAt(index: number): void;
  removeUids(uids: string[]): void;
  move(from: number, to: number): void;
  jump(index: number): void;
  next(): void;
  previous(): void;
  /** The current song can't play: move on in the direction the user was going (back after Previous). */
  skipUnplayable(): void;
  /** Called by the engine when the current track ended. */
  ended(): void;
  play(): void;
  pause(): void;
  toggle(): void;
  stop(): void;
  seekTo(ms: number): void;
  setVolume(v: number): void;
  toggleMute(): void;
  toggleShuffle(): void;
  setShuffle(on: boolean): void;
  cycleRepeat(): void;
  setRepeat(r: Q.QueueState["repeat"]): void;
  clearUpcoming(): void;
  clear(): void;
  setNormalize(on: boolean): void;
  setEndlessOnline(share: number): void;
  setCrossfade(sec: number): void;
  setYoutubeEmbed(on: boolean): void;
  // engine → store
  setPosition(ms: number): void;
  setDuration(ms: number): void;
  setBuffering(b: boolean): void;
  setError(e: string | null): void;
  setPlayingFromEngine(p: boolean): void;
  /** Snapshot for the server (websocket state / handoff). */
  snapshot(): PlaybackState;
  /** Adopt another device's state (take over playback). */
  adopt(state: PlaybackState, tracks: TrackSummary[], autoplay: boolean): void;
}

/** Which way the queue last moved (1 forward, -1 back), so skipping a song that can't play keeps going that way. */
let lastDir: 1 | -1 = 1;

export const usePlayer = create<PlayerStore>()(
  persist(
    (set, get) => ({
      queue: Q.emptyQueue,
      tracks: {},
      context: null,
      playing: false,
      positionMs: 0,
      durationMs: 0,
      buffering: false,
      volume: 0.8,
      muted: false,
      normalize: true,
      endlessOnline: 0.3,
      crossfadeSec: 0,
      youtubeEmbed: true,
      seek: null,
      restartNonce: 0,
      autoUids: [],
      endlessWait: null,
      error: null,

      playTracks(tracks, start = 0, context = null, opts) {
        if (tracks.length === 0) return;
        const entries = tracks.map(entryFromTrack);
        const map = { ...get().tracks };
        for (const t of tracks) map[t.id] = t;
        let queue = get().queue;
        if (opts?.shuffle !== undefined) queue = { ...queue, shuffle: opts.shuffle };
        const startIdx = opts?.shuffle ? Math.floor(Math.random() * tracks.length) : start;
        set({
          tracks: map,
          queue: Q.setQueue(queue, entries, startIdx),
          context,
          playing: true,
          positionMs: 0,
          error: null,
          restartNonce: get().restartNonce + 1,
        });
      },

      playEntries(entries, start = 0, context = null, position = 0) {
        if (entries.length === 0) return;
        set({
          queue: Q.setQueue(get().queue, entries, start),
          context,
          playing: true,
          positionMs: position,
          seek: position > 0 ? { ms: position, nonce: Date.now() } : null,
          error: null,
          restartNonce: get().restartNonce + 1,
        });
      },

      replaceAroundCurrent(entries, context = null) {
        const cur = Q.current(get().queue);
        if (!cur) return get().playEntries(entries, 0, context);
        // Same uid and no restart nonce: the engine sees no switch and carries on.
        set({ queue: Q.setQueue(get().queue, [cur, ...entries], 0), context, playing: true, error: null });
      },

      playRemote(tracks, start = 0, context = null) {
        get().playEntries(tracks.map(entryFromRemote), start, context);
      },

      enqueue(items, mode) {
        const map = { ...get().tracks };
        const entries = items.map((p) => {
          if (p.kind === "track") {
            map[p.track.id] = p.track;
            return entryFromTrack(p.track);
          }
          return entryFromRemote(p.track);
        });
        set({ tracks: map });
        get().enqueueEntries(entries, mode);
      },

      enqueueEntries(entries, mode) {
        const s = get();
        const wasEmpty = s.queue.items.length === 0;
        const auto = new Set(s.autoUids);
        const queue =
          mode === "next"
            ? Q.playNext(s.queue, entries)
            : mode === "auto"
              ? Q.addToEnd(s.queue, entries)
              : Q.addBeforeAuto(s.queue, entries, (uid) => auto.has(uid));
        // Keep only endless entries still in the queue, plus the new ones.
        const inQueue = new Set(queue.items.map((e) => e.uid));
        const autoUids = [...s.autoUids.filter((u) => inQueue.has(u)), ...(mode === "auto" ? entries.map((e) => e.uid) : [])];
        set({ queue, autoUids, ...(wasEmpty ? { positionMs: 0 } : {}) });
      },

      rememberTracks(tracks) {
        const map = { ...get().tracks };
        for (const t of tracks) map[t.id] = t;
        set({ tracks: map });
      },

      applyMatches(matches) {
        const q = get().queue;
        const items = withMatches(q.items, matches);
        // Songs the library has show as it has them (names, cover).
        const owned = matches.flatMap((m) => (m.library && get().tracks[m.library.id] !== m.library ? [m.library] : []));
        const tracks = owned.length ? { ...get().tracks, ...Object.fromEntries(owned.map((t) => [t.id, t])) } : get().tracks;
        if (items !== q.items || tracks !== get().tracks) set({ queue: items !== q.items ? { ...q, items } : q, tracks });
      },

      removeAt(index) {
        const before = Q.current(get().queue);
        const queue = Q.removeAt(get().queue, index);
        const after = Q.current(queue);
        set({ queue, ...(before?.uid !== after?.uid ? { positionMs: 0 } : {}), ...(after ? {} : { playing: false }) });
      },

      removeUids(uids) {
        const before = Q.current(get().queue);
        const queue = Q.removeUids(get().queue, new Set(uids));
        const after = Q.current(queue);
        set({ queue, ...(before?.uid !== after?.uid ? { positionMs: 0 } : {}), ...(after ? {} : { playing: false }) });
      },

      move(from, to) {
        set({ queue: Q.move(get().queue, from, to) });
      },

      jump(index) {
        lastDir = 1;
        set({ queue: Q.jump(get().queue, index), playing: true, positionMs: 0, error: null });
      },

      next() {
        lastDir = 1;
        const r = Q.advance(get().queue);
        if (r.ended) {
          set({ playing: false, endlessWait: waitFor(r.state) });
          return;
        }
        set({
          queue: r.state,
          positionMs: 0,
          error: null,
          ...(r.restart ? { restartNonce: get().restartNonce + 1 } : {}),
        });
      },

      previous() {
        if (get().positionMs > 3000) {
          get().seekTo(0);
          return;
        }
        const before = Q.current(get().queue);
        const queue = Q.back(get().queue);
        const after = Q.current(queue);
        if (before?.uid === after?.uid) {
          get().seekTo(0);
          return;
        }
        lastDir = -1;
        set({ queue, positionMs: 0, error: null });
      },

      skipUnplayable() {
        if (lastDir === -1) {
          const before = Q.current(get().queue);
          const queue = Q.back(get().queue);
          if (Q.current(queue)?.uid !== before?.uid) {
            set({ queue, positionMs: 0, error: null });
            return;
          }
        }
        get().next();
      },

      ended() {
        lastDir = 1;
        const r = Q.advance(get().queue);
        if (r.ended) {
          set({
            playing: false,
            positionMs: 0,
            queue: { ...get().queue },
            seek: { ms: 0, nonce: Date.now() },
            endlessWait: waitFor(r.state),
          });
          return;
        }
        set({
          queue: r.state,
          positionMs: 0,
          ...(r.restart ? { restartNonce: get().restartNonce + 1 } : {}),
        });
      },

      play() {
        if (!Q.current(get().queue)) return;
        set({ playing: true });
      },
      pause() {
        set({ playing: false });
      },
      toggle() {
        if (get().playing) get().pause();
        else get().play();
      },
      stop() {
        set({ playing: false });
      },
      seekTo(ms) {
        set({ seek: { ms: Math.max(0, ms), nonce: Date.now() + Math.random() }, positionMs: Math.max(0, ms) });
      },
      setVolume(v) {
        set({ volume: Math.max(0, Math.min(1, v)), muted: false });
      },
      toggleMute() {
        set({ muted: !get().muted });
      },
      toggleShuffle() {
        set({ queue: Q.toggleShuffle(get().queue) });
      },
      setShuffle(on) {
        if (get().queue.shuffle !== on) get().toggleShuffle();
      },
      cycleRepeat() {
        set({ queue: Q.cycleRepeat(get().queue) });
      },
      setRepeat(r) {
        set({ queue: { ...get().queue, repeat: Q.normalizeRepeat(r) } });
      },
      clearUpcoming() {
        set({ queue: Q.clearUpcoming(get().queue) });
      },
      clear() {
        set({ queue: Q.clearAll(get().queue), playing: false, positionMs: 0, durationMs: 0, context: null });
      },
      setNormalize(on) {
        set({ normalize: on });
      },
      setEndlessOnline(share) {
        set({ endlessOnline: Math.min(1, Math.max(0, share)) });
      },
      setCrossfade(sec) {
        set({ crossfadeSec: Math.max(0, Math.min(12, sec)) });
      },
      setYoutubeEmbed(on) {
        set({ youtubeEmbed: on });
      },

      setPosition(ms) {
        set({ positionMs: ms });
      },
      setDuration(ms) {
        set({ durationMs: ms });
      },
      setBuffering(b) {
        if (get().buffering !== b) set({ buffering: b });
      },
      setError(e) {
        set({ error: e });
      },
      setPlayingFromEngine(p) {
        if (get().playing !== p) set({ playing: p });
      },

      snapshot() {
        const s = get();
        return {
          queue: s.queue.items,
          index: s.queue.index,
          position_ms: Math.round(s.positionMs),
          playing: s.playing,
          volume: s.volume,
          shuffle: s.queue.shuffle,
          repeat: s.queue.repeat,
          context: s.context,
          updated_at: Date.now(),
        };
      },

      adopt(state, tracks, autoplay) {
        const map = { ...get().tracks };
        for (const t of tracks) map[t.id] = t;
        // Account for time elapsed since the snapshot while it was playing.
        const drift = state.playing ? Math.max(0, Date.now() - state.updated_at) : 0;
        const pos = state.position_ms + drift;
        set({
          tracks: map,
          queue: {
            items: state.queue,
            index: Math.min(state.index, state.queue.length - 1),
            shuffle: state.shuffle,
            original: null,
            repeat: Q.normalizeRepeat(state.repeat),
          },
          context: state.context,
          volume: state.volume,
          positionMs: pos,
          seek: { ms: pos, nonce: Date.now() },
          playing: autoplay,
          restartNonce: get().restartNonce + 1,
        });
      },
    }),
    {
      name: "jammie-player",
      version: 4,
      storage: createJSONStorage(() => localStorage),
      migrate: (persisted, version) => {
        const s = persisted as { queue?: Q.QueueState };
        // v1 had repeat-one; it is now read as repeat all.
        if (version < 2 && s?.queue) s.queue = { ...s.queue, repeat: Q.normalizeRepeat(s.queue.repeat) };
        // v3: endless is the default (it replaced a separate autoplay setting).
        if (version < 3 && s?.queue && s.queue.repeat === "off") s.queue = { ...s.queue, repeat: "endless" };
        // v4: the on/off setting for music you don't have became a share.
        const o = s as { endlessOnline?: unknown };
        if (version < 4 && typeof o.endlessOnline === "boolean") o.endlessOnline = o.endlessOnline ? 0.3 : 0;
        return s as PlayerStore;
      },
      partialize: (s) => {
        const ids = new Set(s.queue.items.map((e) => e.track_id ?? e.remote?.library_track_id).filter(Boolean) as string[]);
        const tracks: Record<string, TrackSummary> = {};
        for (const id of ids) if (s.tracks[id]) tracks[id] = s.tracks[id];
        return {
          queue: s.queue,
          tracks,
          context: s.context,
          positionMs: s.positionMs,
          volume: s.volume,
          muted: s.muted,
          normalize: s.normalize,
          endlessOnline: s.endlessOnline,
          crossfadeSec: s.crossfadeSec,
          youtubeEmbed: s.youtubeEmbed,
          autoUids: s.autoUids,
        };
      },
      onRehydrateStorage: () => (state) => {
        if (state && state.positionMs > 0) {
          state.seek = { ms: state.positionMs, nonce: Date.now() };
        }
      },
    },
  ),
);

/** Whether the queue keeps going on its own (endless mode). */
export function keepsGoing(q: Q.QueueState): boolean {
  return q.repeat === "endless";
}

/** In endless mode, the entry to resume after once the queue is topped up. */
function waitFor(q: Q.QueueState): string | null {
  return keepsGoing(q) ? (Q.current(q)?.uid ?? null) : null;
}

export function currentEntry(): QueueEntry | null {
  return Q.current(usePlayer.getState().queue);
}

/** Display info for a queue entry. */
export function entryInfo(e: QueueEntry | null, tracks: Record<string, TrackSummary>): NowPlayingInfo | null {
  if (!e) return null;
  if (e.track_id) {
    const t = tracks[e.track_id];
    if (!t) {
      return {
        title: "Loading…",
        artist: "",
        album: null,
        cover: null,
        coverUrl: null,
        color: null,
        durationMs: null,
        trackId: e.track_id,
        albumId: null,
        artistIds: [],
      };
    }
    return {
      title: t.title,
      artist: t.artist_credit,
      album: t.album_title,
      cover: t.cover,
      coverUrl: null,
      color: t.cover_color,
      durationMs: t.duration_ms,
      trackId: t.id,
      albumId: t.album_id,
      artistIds: t.artists.map((a) => a.id),
    };
  }
  if (e.remote) {
    const r = e.remote;
    // An online song the library has (matched): shown as the library has it.
    const lib = r.library_track_id ? tracks[r.library_track_id] : undefined;
    if (lib) {
      return {
        title: lib.title,
        artist: lib.artist_credit,
        album: lib.album_title,
        cover: lib.cover,
        coverUrl: r.artwork_url,
        color: lib.cover_color,
        durationMs: r.duration_ms ?? lib.duration_ms,
        trackId: lib.id,
        albumId: lib.album_id,
        artistIds: lib.artists.map((a) => a.id),
      };
    }
    return {
      title: r.title,
      artist: r.artist,
      album: r.album,
      cover: null,
      coverUrl: r.artwork_url,
      color: null,
      durationMs: r.duration_ms,
      trackId: r.library_track_id,
      albumId: null,
      artistIds: [],
    };
  }
  return null;
}
