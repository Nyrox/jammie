// The OS media controls (notification, lock screen, headset buttons): the browser's Media
// Session API on the web; in the Android app a plugin that also keeps playback running in the
// background (foreground service).
import { MediaSession as NativeSession } from "@jofr/capacitor-media-session";
import { isNative } from "./native";

export interface Metadata {
  title: string;
  artist: string;
  album: string;
  artwork: { src: string; sizes: string }[];
}

const web = typeof navigator !== "undefined" && "mediaSession" in navigator ? navigator.mediaSession : null;

export const mediaSessionSupported = isNative || !!web;

export function setMetadata(m: Metadata | null): void {
  if (isNative) {
    // The plugin loads the artwork itself: give it absolute URLs.
    if (m) void NativeSession.setMetadata({ ...m, artwork: m.artwork.map((a) => ({ ...a, src: new URL(a.src, location.href).href })) }).catch(() => {});
    return;
  }
  if (web) web.metadata = m ? new MediaMetadata(m) : null;
}

/** Ten seconds of 8-bit silence (a WAV), as an object URL. */
function silence(seconds = 10, rate = 8000): string {
  const n = seconds * rate;
  const v = new DataView(new ArrayBuffer(44 + n));
  const str = (o: number, t: string) => [...t].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
  str(0, "RIFF");
  v.setUint32(4, 36 + n, true);
  str(8, "WAVE");
  str(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); // PCM
  v.setUint16(22, 1, true); // mono
  v.setUint32(24, rate, true);
  v.setUint32(28, rate, true);
  v.setUint16(32, 1, true);
  v.setUint16(34, 8, true);
  str(36, "data");
  v.setUint32(40, n, true);
  new Uint8Array(v.buffer, 44).fill(128);
  return URL.createObjectURL(new Blob([v.buffer], { type: "audio/wav" }));
}

let keepAlive: HTMLAudioElement | null = null;

/**
 * Chrome hands media keys (and its media controls) only to a page with an audible media element,
 * and an element routed through Web Audio (as the player's are) doesn't count. So while music
 * plays, a looping silent element plays too.
 */
function keepMediaKeys(playing: boolean): void {
  if (!keepAlive) {
    if (!playing) return;
    keepAlive = new Audio(silence());
    keepAlive.loop = true;
    keepAlive.volume = 0.01;
  }
  if (playing) void keepAlive.play().catch(() => {});
  else keepAlive.pause();
}

export function setPlaybackState(playing: boolean): void {
  if (isNative) void NativeSession.setPlaybackState({ playbackState: playing ? "playing" : "paused" }).catch(() => {});
  else if (web) {
    keepMediaKeys(playing);
    web.playbackState = playing ? "playing" : "paused";
  }
}

export function setPositionState(s: { duration: number; position: number; playbackRate: number }): void {
  if (isNative) void NativeSession.setPositionState(s).catch(() => {});
  else web?.setPositionState?.(s);
}

export function setActionHandler(action: MediaSessionAction, handler: (d: MediaSessionActionDetails) => void): void {
  if (isNative) {
    void NativeSession.setActionHandler({ action }, (d) => handler(d as unknown as MediaSessionActionDetails)).catch(() => {});
    return;
  }
  try {
    web?.setActionHandler(action, handler);
  } catch {
    /* unsupported action */
  }
}
