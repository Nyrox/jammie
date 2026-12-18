// YouTubePlayer: plays YouTube tracks through YouTube's IFrame Player API in a hidden iframe, so
// they start instantly instead of waiting for the server to resolve a stream with yt-dlp.
// Reports through the same callbacks as AudioEngine. Normalisation and crossfade don't apply:
// the audio never leaves YouTube's player.
import type { EngineCallbacks } from "./engine";

interface YTPlayer {
  loadVideoById(o: { videoId: string; startSeconds?: number }): void;
  cueVideoById(o: { videoId: string; startSeconds?: number }): void;
  playVideo(): void;
  pauseVideo(): void;
  stopVideo(): void;
  seekTo(seconds: number, allowSeekAhead: boolean): void;
  setVolume(v: number): void;
  mute(): void;
  unMute(): void;
  getCurrentTime(): number;
  getDuration(): number;
}
interface YTNamespace {
  Player: new (
    el: HTMLElement,
    opts: {
      host?: string;
      width?: number;
      height?: number;
      playerVars?: Record<string, string | number>;
      events?: {
        onReady?: () => void;
        onStateChange?: (e: { data: number }) => void;
        onError?: (e: { data: number }) => void;
      };
    },
  ) => YTPlayer;
}
declare global {
  interface Window {
    YT?: YTNamespace;
    onYouTubeIframeAPIReady?: () => void;
  }
}

const ENDED = 0;
const PLAYING = 1;
const PAUSED = 2;
const BUFFERING = 3;

/** YouTube refuses to embed the video (101/150) or doesn't know it (100): worth another source. */
export const isEmbedRefusal = (code: number) => code === 100 || code === 101 || code === 150;

let apiPromise: Promise<YTNamespace> | null = null;
function loadApi(): Promise<YTNamespace> {
  if (window.YT?.Player) return Promise.resolve(window.YT);
  apiPromise ??= new Promise((resolve, reject) => {
    const prev = window.onYouTubeIframeAPIReady;
    window.onYouTubeIframeAPIReady = () => {
      prev?.();
      resolve(window.YT!);
    };
    const s = document.createElement("script");
    s.src = "https://www.youtube.com/iframe_api";
    s.async = true;
    s.onerror = () => {
      apiPromise = null;
      reject(new Error("Couldn't load the YouTube player"));
    };
    document.head.appendChild(s);
  });
  return apiPromise;
}

export class YouTubePlayer {
  private player: YTPlayer | null = null;
  private ready: Promise<YTPlayer> | null = null;
  private uid: string | null = null;
  private videoId: string | null = null;
  private wantPlay = false;
  private volume = 0.8;
  private muted = false;
  private timer: ReturnType<typeof setInterval> | null = null;
  private lastDuration = 0;

  constructor(
    private cb: EngineCallbacks,
    /** The video can't be played here (e.g. embedding disabled); the caller may try elsewhere. */
    private onRefused: (uid: string, code: number) => void,
  ) {}

  private ensurePlayer(): Promise<YTPlayer> {
    this.ready ??= loadApi().then(
      (YT) =>
        new Promise<YTPlayer>((resolve) => {
          // Kept in the DOM but invisible: a 1×1 transparent box the user can't interact with.
          const host = document.createElement("div");
          host.setAttribute("aria-hidden", "true");
          host.style.cssText = "position:fixed;left:0;bottom:0;width:1px;height:1px;opacity:0;pointer-events:none;overflow:hidden;z-index:-1";
          const target = document.createElement("div");
          host.appendChild(target);
          document.body.appendChild(host);
          const p: YTPlayer = new YT.Player(target, {
            host: "https://www.youtube-nocookie.com",
            width: 1,
            height: 1,
            playerVars: { autoplay: 0, controls: 0, disablekb: 1, fs: 0, playsinline: 1, rel: 0, origin: window.location.origin },
            events: {
              onReady: () => {
                this.player = p;
                this.applyVolume();
                resolve(p);
              },
              onStateChange: (e) => this.onState(e.data),
              onError: (e) => this.onError(e.data),
            },
          });
        }),
      (e: unknown) => {
        this.ready = null;
        throw e;
      },
    );
    return this.ready;
  }

  private onState(state: number) {
    if (state === PLAYING) {
      this.cb.onBuffering(false);
      this.cb.onPlayingChange(true);
      this.startTimer();
      this.reportDuration();
    } else if (state === PAUSED) {
      this.stopTimer();
      if (!this.wantPlay) this.cb.onPlayingChange(false);
    } else if (state === BUFFERING) {
      this.cb.onBuffering(true);
    } else if (state === ENDED) {
      this.stopTimer();
      if (this.uid) this.cb.onEnded();
    }
  }

  private onError(code: number) {
    this.stopTimer();
    const uid = this.uid;
    if (!uid) return;
    if (isEmbedRefusal(code)) this.onRefused(uid, code);
    else this.cb.onError(code === 2 ? "Invalid YouTube video" : "YouTube playback failed");
  }

  private reportDuration() {
    const d = this.player?.getDuration() ?? 0;
    if (d > 0 && d !== this.lastDuration) {
      this.lastDuration = d;
      this.cb.onDuration(d * 1000);
    }
  }

  private startTimer() {
    this.stopTimer();
    this.timer = setInterval(() => {
      if (!this.player) return;
      this.cb.onTime(this.player.getCurrentTime() * 1000);
      this.reportDuration();
    }, 250);
  }
  private stopTimer() {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
  }

  private applyVolume() {
    if (!this.player) return;
    // Same perceptual curve as AudioEngine.
    this.player.setVolume(Math.round(this.volume * this.volume * 100));
    if (this.muted) this.player.mute();
    else this.player.unMute();
  }

  currentUid(): string | null {
    return this.uid;
  }

  /** Warm up the API and the iframe so the first YouTube play starts without the setup cost. */
  warmUp(): void {
    void this.ensurePlayer().catch(() => undefined);
  }

  load(uid: string, videoId: string, autoplay: boolean, startMs = 0): void {
    // The previous video's clock must not report into the new one.
    this.stopTimer();
    this.uid = uid;
    this.videoId = videoId;
    this.wantPlay = autoplay;
    this.lastDuration = 0;
    this.cb.onBuffering(true);
    this.ensurePlayer().then(
      (p) => {
        if (this.uid !== uid) return;
        const o = { videoId, startSeconds: startMs / 1000 };
        if (this.wantPlay) p.loadVideoById(o);
        else {
          p.cueVideoById(o);
          this.cb.onBuffering(false);
        }
      },
      (e: unknown) => this.uid === uid && this.cb.onError(e instanceof Error ? e.message : "YouTube playback failed"),
    );
  }

  play(): void {
    this.wantPlay = true;
    this.player?.playVideo();
  }

  pause(): void {
    this.wantPlay = false;
    this.player?.pauseVideo();
  }

  /** Stop and forget the current video (another engine takes over). */
  stop(): void {
    this.wantPlay = false;
    this.stopTimer();
    this.uid = null;
    this.videoId = null;
    this.player?.stopVideo();
  }

  seek(ms: number): void {
    this.player?.seekTo(ms / 1000, true);
    this.cb.onTime(ms);
  }

  restart(): void {
    this.seek(0);
    if (this.wantPlay) this.play();
  }

  setVolume(v: number, muted: boolean): void {
    this.volume = v;
    this.muted = muted;
    this.applyVolume();
  }

  isActive(): boolean {
    return this.videoId !== null;
  }
}
