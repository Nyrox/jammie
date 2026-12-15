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

export function setPlaybackState(playing: boolean): void {
  if (isNative) void NativeSession.setPlaybackState({ playbackState: playing ? "playing" : "paused" }).catch(() => {});
  else if (web) web.playbackState = playing ? "playing" : "paused";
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
