// Connects the player store to the AudioEngine, Media Session and play reporting.
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { artUrl, remoteArtUrl, remoteStreamUrl, streamUrl } from "@/api/urls";
import type { QueueEntry, TrackSummary } from "@/api/types";
import { supportedCodecs } from "@/lib/codecs";
import { applyAccent } from "@/lib/color";
import { localTrackUrl } from "@/offline/downloads";
import { useAuth } from "@/stores/auth";
import { entryInfo, usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { AudioEngine, type EngineCallbacks, type LoadSpec } from "./engine";
import { PlayReporter } from "./reporter";
import { YouTubePlayer } from "./youtube";
import { initEndless } from "./endless";

let engine: AudioEngine | null = null;
/** YouTube tracks play in YouTube's own (hidden) player; everything else in `engine`. */
let yt: YouTubePlayer | null = null;
const reporter = new PlayReporter();

export function getEngine(): AudioEngine | null {
  return engine;
}

/** Videos YouTube refused to embed: these go through the server stream (yt-dlp) instead. */
const notEmbeddable = new Set<string>();

/** The YouTube video to play in the embedded player, if this entry is one. */
function youtubeVideo(entry: QueueEntry): string | null {
  const r = entry.remote;
  if (!usePlayer.getState().youtubeEmbed) return null;
  return r?.provider === "youtube" && r.streamable && !notEmbeddable.has(r.id) ? r.id : null;
}

/** The player currently responsible for playback controls. */
function active(): AudioEngine | YouTubePlayer | null {
  return yt?.isActive() ? yt : engine;
}

/** Load the YouTube player ahead of the first click (e.g. when online results are shown). */
export function warmUpYouTube(): void {
  if (usePlayer.getState().youtubeEmbed) yt?.warmUp();
}

/** Audio for visualisers; see `AudioEngine.analysisTap`. Call from a user gesture. */
export function visualizerTap(): { context: AudioContext; node: AudioNode } | null {
  return engine?.analysisTap() ?? null;
}

/**
 * Whether the current track plays in the hidden YouTube embed. Its audio stays inside the
 * cross-origin iframe, so Web Audio (and the visualizer) can't see it. YouTube tracks streamed
 * through the server play in the audio engine and are visualised like any other track.
 */
export function playingInYouTubeEmbed(): boolean {
  return !!yt?.isActive();
}

async function srcFor(entry: QueueEntry, track: TrackSummary | undefined): Promise<LoadSpec | null> {
  if (entry.track_id) {
    const local = await localTrackUrl(entry.track_id);
    const quality = useAuth.getState().deviceSettings().stream_quality;
    return {
      uid: entry.uid,
      src: local ?? streamUrl(entry.track_id, quality, supportedCodecs()),
      gainDb: track?.gain_db ?? null,
      peak: track?.peak ?? null,
    };
  }
  if (entry.remote) {
    if (!entry.remote.streamable) return null;
    return { uid: entry.uid, src: remoteStreamUrl(entry.remote.provider, entry.remote.id), gainDb: null, peak: null };
  }
  return null;
}

const fetching = new Set<string>();
/** Make sure we have TrackSummary metadata for queue entries (after handoff/remote commands). */
function ensureMetadata(entries: QueueEntry[]) {
  const { tracks } = usePlayer.getState();
  for (const e of entries) {
    if (!e.track_id || tracks[e.track_id] || fetching.has(e.track_id)) continue;
    fetching.add(e.track_id);
    api.tracks
      .get(e.track_id)
      .then((d) => usePlayer.getState().rememberTracks([d.track]))
      .catch(() => undefined)
      .finally(() => fetching.delete(e.track_id!));
  }
}

function updateMediaSession() {
  if (!("mediaSession" in navigator)) return;
  const s = usePlayer.getState();
  const info = entryInfo(Q.current(s.queue), s.tracks);
  if (!info) {
    navigator.mediaSession.metadata = null;
    return;
  }
  const art = info.cover
    ? [128, 256, 512].map((size) => ({ src: artUrl(info.cover, size as 128 | 256 | 512)!, sizes: `${size}x${size}` }))
    : info.coverUrl
      ? [{ src: remoteArtUrl(info.coverUrl)!, sizes: "512x512" }]
      : [];
  navigator.mediaSession.metadata = new MediaMetadata({
    title: info.title,
    artist: info.artist,
    album: info.album ?? "",
    artwork: art,
  });
}

function updatePositionState() {
  if (!("mediaSession" in navigator) || !navigator.mediaSession.setPositionState) return;
  const s = usePlayer.getState();
  if (!s.durationMs || !Number.isFinite(s.durationMs)) return;
  try {
    navigator.mediaSession.setPositionState({
      duration: s.durationMs / 1000,
      position: Math.min(s.positionMs, s.durationMs) / 1000,
      playbackRate: 1,
    });
  } catch {
    /* ignore invalid states */
  }
}

function setupMediaSessionHandlers() {
  if (!("mediaSession" in navigator)) return;
  const ms = navigator.mediaSession;
  const p = () => usePlayer.getState();
  const handlers: [MediaSessionAction, MediaSessionActionHandler][] = [
    ["play", () => p().play()],
    ["pause", () => p().pause()],
    ["stop", () => p().pause()],
    ["previoustrack", () => p().previous()],
    ["nexttrack", () => p().next()],
    ["seekto", (d) => d.seekTime !== undefined && p().seekTo(d.seekTime * 1000)],
    ["seekbackward", (d) => p().seekTo(p().positionMs - (d.seekOffset ?? 10) * 1000)],
    ["seekforward", (d) => p().seekTo(p().positionMs + (d.seekOffset ?? 10) * 1000)],
  ];
  for (const [a, h] of handlers) {
    try {
      ms.setActionHandler(a, h);
    } catch {
      /* unsupported action */
    }
  }
}

let loadToken = 0;
let consecutiveErrors = 0;

async function loadCurrent(autoplay: boolean, startMs: number) {
  const s = usePlayer.getState();
  const entry = Q.current(s.queue);
  if (!engine) return;
  const token = ++loadToken;
  if (!entry) {
    engine.stop();
    yt?.stop();
    reporter.switchTo(null, null);
    updateMediaSession();
    return;
  }
  const track = entry.track_id ? s.tracks[entry.track_id] : undefined;
  const video = youtubeVideo(entry);
  if (video && yt) {
    reporter.switchTo(entry, null, s.context);
    yt.load(entry.uid, video, autoplay, startMs);
    engine.pause();
    updateMediaSession();
    applyAccent(null);
    void preloadNext();
    return;
  }
  yt?.stop();
  const spec = await srcFor(entry, track);
  if (token !== loadToken) return;
  reporter.switchTo(entry, track ?? null, s.context);
  if (!spec) {
    toast.error("This track can't be streamed directly — skipping");
    usePlayer.getState().next();
    return;
  }
  engine.load(spec, autoplay, startMs);
  updateMediaSession();
  applyAccent(track?.cover_color ?? null);
  void preloadNext();
}

async function preloadNext() {
  const s = usePlayer.getState();
  const next = Q.peekNext(s.queue);
  if (!engine || !next || next.uid === Q.current(s.queue)?.uid) return;
  // The embedded player loads on demand; preloading would make the server resolve it with yt-dlp.
  if (youtubeVideo(next)) return;
  const spec = await srcFor(next, next.track_id ? s.tracks[next.track_id] : undefined);
  engine.preload(spec);
}

export function initAudio(): void {
  if (engine) return;
  const callbacks: EngineCallbacks = {
    onTime: (ms) => {
      const st = usePlayer.getState();
      st.setPosition(ms);
      reporter.tick(ms);
      if (Math.abs(ms - st.positionMs) > 4000 || Math.floor(ms / 5000) !== Math.floor(st.positionMs / 5000)) {
        updatePositionState();
      }
    },
    onDuration: (ms) => {
      usePlayer.getState().setDuration(ms);
      reporter.setDuration(ms);
      updatePositionState();
    },
    onEnded: () => {
      consecutiveErrors = 0;
      reporter.ended();
      usePlayer.getState().ended();
    },
    onPlayingChange: (playing) => {
      if (playing) consecutiveErrors = 0;
      usePlayer.getState().setPlayingFromEngine(playing);
      if ("mediaSession" in navigator) navigator.mediaSession.playbackState = playing ? "playing" : "paused";
    },
    onBuffering: (b) => usePlayer.getState().setBuffering(b),
    onError: (msg) => {
      consecutiveErrors++;
      usePlayer.getState().setError(msg);
      const info = entryInfo(Q.current(usePlayer.getState().queue), usePlayer.getState().tracks);
      toast.error(msg, { description: info ? `${info.title} — ${info.artist}` : undefined });
      if (consecutiveErrors < 5) setTimeout(() => usePlayer.getState().next(), 800);
      else usePlayer.getState().pause();
    },
  };
  // Each player reports only while it is the one playing: pausing the audio engine when a YouTube
  // track starts must not pause the YouTube player through the store.
  const only = (when: () => boolean): EngineCallbacks =>
    Object.fromEntries(
      Object.entries(callbacks).map(([k, f]) => [k, (...a: unknown[]) => when() && (f as (...x: unknown[]) => void)(...a)]),
    ) as unknown as EngineCallbacks;
  engine = new AudioEngine(only(() => !yt?.isActive()));
  yt = new YouTubePlayer(only(() => !!yt?.isActive()), (uid, code) => {
    // Embedding disabled for this video: play it through the server stream instead.
    const cur = Q.current(usePlayer.getState().queue);
    if (cur?.uid !== uid || !cur.remote) return;
    console.info(`YouTube won't embed ${cur.remote.id} (error ${code}); using the server stream`);
    notEmbeddable.add(cur.remote.id);
    void loadCurrent(usePlayer.getState().playing, 0);
  });
  setupMediaSessionHandlers();
  reporter.recover();

  const initial = usePlayer.getState();
  engine.setVolume(initial.volume, initial.muted);
  yt.setVolume(initial.volume, initial.muted);
  engine.setNormalize(initial.normalize);
  engine.setCrossfade(initial.crossfadeSec);
  ensureMetadata(initial.queue.items);
  // Restore the last track paused at its position (autoplay is blocked after reload anyway).
  if (Q.current(initial.queue)) {
    usePlayer.setState({ playing: false });
    void loadCurrent(false, initial.positionMs);
  }

  usePlayer.subscribe((s, prev) => {
    if (!engine) return;
    const cur = Q.current(s.queue);
    const prevCur = Q.current(prev.queue);
    if (s.queue.items !== prev.queue.items) ensureMetadata(s.queue.items);

    const player = active() ?? engine;
    const switched = cur?.uid !== prevCur?.uid;
    if (switched || (s.restartNonce !== prev.restartNonce && cur && player.currentUid() !== cur.uid)) {
      const start = s.seek && s.seek !== prev.seek ? s.seek.ms : 0;
      void loadCurrent(s.playing, start);
    } else if (s.restartNonce !== prev.restartNonce) {
      reporter.switchTo(cur, cur?.track_id ? (s.tracks[cur.track_id] ?? null) : null, s.context);
      player.restart();
    } else if (s.seek && s.seek !== prev.seek) {
      reporter.seeked(s.seek.ms);
      player.seek(s.seek.ms);
    }

    if (s.playing !== prev.playing && !switched) {
      if (s.playing) player.play();
      else player.pause();
    }
    if (s.volume !== prev.volume || s.muted !== prev.muted) {
      engine.setVolume(s.volume, s.muted);
      yt?.setVolume(s.volume, s.muted);
    }
    if (s.normalize !== prev.normalize) engine.setNormalize(s.normalize);
    if (s.crossfadeSec !== prev.crossfadeSec) engine.setCrossfade(s.crossfadeSec);
    if (!switched && (s.queue.items !== prev.queue.items || s.queue.repeat !== prev.queue.repeat)) void preloadNext();
    if (cur?.track_id && s.tracks[cur.track_id] !== prev.tracks[cur.track_id]) {
      updateMediaSession();
      applyAccent(s.tracks[cur.track_id]?.cover_color ?? null);
    }
  });

  window.addEventListener("pagehide", () => reporter.persist());
  initEndless();
}
