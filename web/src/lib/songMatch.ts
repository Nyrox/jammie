// Every online song in the queue gets matched on a best-effort basis (POST /remote/match):
// a bare YouTube upload gets the song's proper names, album and artwork, songs the library has
// (from whichever source) are marked, and a source ranked higher in the settings is found for
// downloading. Answers go to the match store; the queue entries take the better descriptions
// (what plays doesn't change).

import { useEffect } from "react";
import { api } from "@/api/endpoints";
import type { QueueEntry, RemoteTrack } from "@/api/types";
import { remoteKey, useMatches } from "@/stores/matches";
import { isOffline } from "@/stores/net";
import { usePlayer } from "@/stores/player";
import { debounce } from "@/lib/utils";

/** Songs per full request (the server takes up to 25; smaller batches show results sooner). */
const BATCH = 8;
/** Songs per quick (library only) request. */
const QUICK_BATCH = 25;
/** A song whose matching failed (server unreachable…) is tried again after this long. */
const RETRY_MS = 60_000;

/** Online songs in the queue still to match, nearest the current one first (upcoming before played). */
export function toMatch(items: QueueEntry[], index: number, done: (key: string) => boolean, limit = BATCH): RemoteTrack[] {
  const order: number[] = [];
  const cur = Math.max(index, 0);
  for (let i = cur; i < items.length; i++) order.push(i);
  for (let i = Math.min(cur, items.length) - 1; i >= 0; i--) order.push(i);
  const out: RemoteTrack[] = [];
  const seen = new Set<string>();
  for (const i of order) {
    const r = items[i].remote;
    if (!r) continue;
    const k = remoteKey(r);
    if (seen.has(k) || done(k)) continue;
    seen.add(k);
    out.push(r);
    if (out.length >= limit) break;
  }
  return out;
}

const failedAt = new Map<string, number>();
let running = false;
let retryTimer: ReturnType<typeof setTimeout> | undefined;

/** Match what's left in the queue, a batch at a time, until nothing is. */
async function pump(): Promise<void> {
  if (running) return;
  running = true;
  try {
    for (;;) {
      if (isOffline()) return;
      const { queue } = usePlayer.getState();
      const { matches, complete, stale } = useMatches.getState();
      const now = Date.now();
      const failed = (k: string) => now - (failedAt.get(k) ?? 0) < RETRY_MS;
      // First what the library knows about new songs (at once), then the full lookups (slower).
      let local = true;
      let batch = toMatch(queue.items, queue.index, (k) => !!matches[k] || failed(k), QUICK_BATCH);
      if (batch.length === 0) {
        local = false;
        batch = toMatch(queue.items, queue.index, (k) => (!!complete[k] && !stale[k]) || failed(k), BATCH);
      }
      if (batch.length === 0) return;
      try {
        const res = await api.remote.match({ tracks: batch, ...(local ? { local } : {}) });
        useMatches.getState().put(res, !local);
        usePlayer.getState().applyMatches(res);
      } catch {
        for (const t of batch) failedAt.set(remoteKey(t), Date.now());
        clearTimeout(retryTimer);
        retryTimer = setTimeout(() => void pump(), RETRY_MS);
      }
    }
  } finally {
    running = false;
  }
}

/** Keep the queue's online songs matched while signed in. */
export function useQueueMatching(): void {
  useEffect(() => {
    const kick = debounce(() => void pump(), 400);
    kick();
    const offPlayer = usePlayer.subscribe((s, prev) => {
      if (s.queue.items !== prev.queue.items || s.queue.index !== prev.queue.index) kick();
    });
    const offMatches = useMatches.subscribe((s, prev) => {
      if (s.stale !== prev.stale && Object.keys(s.stale).length) kick();
    });
    return () => {
      offPlayer();
      offMatches();
      clearTimeout(retryTimer);
    };
  }, []);
}
