// "Play in Jammie" from YouTube: the Firefox extension (repo: extensions/play-from-youtube/)
// reads the video ids off a YouTube page (a song, or a mix's list, which YouTube doesn't let you
// share) and posts them into this page. The songs replace the queue.
//
// Message in:  { type: "jammie-open", nonce, start, items: [{ id, title?, artist?, durationMs? }] }
// Message out: { type: "jammie-open-ack", nonce } as soon as it's taken (the extension retries
// until then, as the app may still be loading).

import { useEffect } from "react";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import type { RemoteTrack } from "@/api/types";
import { usePlayer } from "@/stores/player";
import { toastFor } from "@/lib/notify";
const toast = toastFor("playback");

export interface HandoffItem {
  id: string;
  title?: string;
  artist?: string;
  durationMs?: number;
}

const VIDEO_ID = /^[A-Za-z0-9_-]{11}$/;
const MAX_ITEMS = 200;
const LOOKUPS_AT_ONCE = 6;
const seen = new Set<string>();

/** The items of a message, or null when it isn't one of ours. */
export function parseHandoff(data: unknown): { nonce: string; start: number; items: HandoffItem[] } | null {
  const d = data as { type?: unknown; nonce?: unknown; start?: unknown; items?: unknown } | null;
  if (!d || d.type !== "jammie-open" || typeof d.nonce !== "string" || !Array.isArray(d.items)) return null;
  const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim().slice(0, 300) : undefined);
  const items: HandoffItem[] = [];
  const ids = new Set<string>();
  for (const raw of d.items.slice(0, MAX_ITEMS) as Record<string, unknown>[]) {
    if (!raw || typeof raw.id !== "string" || !VIDEO_ID.test(raw.id) || ids.has(raw.id)) continue;
    ids.add(raw.id);
    const ms = typeof raw.durationMs === "number" && raw.durationMs > 0 ? raw.durationMs : undefined;
    items.push({ id: raw.id, title: str(raw.title), artist: str(raw.artist), durationMs: ms });
  }
  if (items.length === 0) return null;
  const start = typeof d.start === "number" && Number.isInteger(d.start) ? Math.min(Math.max(d.start, 0), items.length - 1) : 0;
  return { nonce: d.nonce, start, items };
}

/** What the page said about a video, for when YouTube Music doesn't know it. */
export function fallbackTrack(it: HandoffItem): RemoteTrack {
  // Auto-generated "Artist - Topic" channels carry the artist's name.
  const artist = (it.artist ?? "").replace(/ - Topic$/, "").replace(/VEVO$/, "").trim() || "YouTube";
  return {
    provider: "youtube",
    id: it.id,
    url: `https://music.youtube.com/watch?v=${it.id}`,
    title: it.title ?? it.id,
    artist,
    artists: [artist],
    album: null,
    album_id: null,
    duration_ms: it.durationMs ?? null,
    artwork_url: `https://i.ytimg.com/vi/${it.id}/hqdefault.jpg`,
    isrc: null,
    track_number: null,
    disc_number: null,
    year: null,
    streamable: true,
    library_track_id: null,
  };
}

async function mapPool<T, R>(items: T[], n: number, f: (t: T) => Promise<R>): Promise<R[]> {
  const out = new Array<R>(items.length);
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const i = next++;
      out[i] = await f(items[i]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(n, items.length) }, worker));
  return out;
}

/** Look the songs up (YouTube Music names songs and artists properly) and play them. */
export async function playHandoff(items: HandoffItem[], start: number): Promise<void> {
  const id = toast.loading(items.length === 1 ? "Opening the song from YouTube…" : `Opening ${items.length} songs from YouTube…`);
  try {
    const tracks = await mapPool(items, LOOKUPS_AT_ONCE, (it) => api.remote.track("youtube", it.id).catch(() => fallbackTrack(it)));
    usePlayer.getState().playRemote(tracks, start, { kind: "search", id: null });
    toast.success(tracks.length === 1 ? `Playing ${tracks[0].title}` : `Playing ${tracks.length} songs from YouTube`, { id });
  } catch (e) {
    toast.error(`Couldn't open it: ${errorMessage(e)}`, { id });
  }
}

/** Take hand-offs from the extension while signed in. */
export function useYoutubeHandoff(): void {
  useEffect(() => {
    const on = (e: MessageEvent) => {
      if (e.source !== window || e.origin !== location.origin) return;
      const h = parseHandoff(e.data);
      if (!h) return;
      window.postMessage({ type: "jammie-open-ack", nonce: h.nonce }, location.origin);
      if (seen.has(h.nonce)) return;
      seen.add(h.nonce);
      void playHandoff(h.items, h.start);
    };
    window.addEventListener("message", on);
    // Tell an extension that's waiting that it can send now.
    window.postMessage({ type: "jammie-open-ready" }, location.origin);
    return () => window.removeEventListener("message", on);
  }, []);
}
