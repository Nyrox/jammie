// Offline downloads: pins live on the server (per device); this module mirrors the resulting
// file list into IndexedDB and hands out object URLs to the player.
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { downloadUrl } from "@/api/urls";
import type { DevicePin, EntityType, OfflineTrack, PinsResponse, StreamQuality } from "@/api/types";
import { useAuth } from "@/stores/auth";
import { pinKey, useDownloads } from "@/stores/downloads";
import { isOffline } from "@/stores/net";
import { db, getMeta, setMeta, type PinsSnapshot } from "./db";
import { enqueue } from "./sync";
const toast = toastFor("downloads");

const PINS = "pins";
const CONCURRENCY = 2;
const objectUrls = new Map<string, string>();
let running = false;
let rerun = false;

export async function loadDownloadState(): Promise<void> {
  const rows = await db.downloads.toArray();
  const bytes = rows.reduce((s, r) => s + r.size, 0);
  useDownloads.getState().setDownloaded(
    rows.map((r) => r.trackId),
    bytes,
  );
  const snap = await getMeta<PinsSnapshot>(PINS);
  if (snap) useDownloads.getState().setPins(snap.pins);
}

/** Object URL for a downloaded track, or null. */
export async function localTrackUrl(trackId: string): Promise<string | null> {
  const cached = objectUrls.get(trackId);
  if (cached) return cached;
  if (!useDownloads.getState().downloaded.has(trackId)) return null;
  const row = await db.downloads.get(trackId);
  if (!row) return null;
  const url = URL.createObjectURL(row.blob);
  objectUrls.set(trackId, url);
  return url;
}

function releaseUrl(trackId: string) {
  const u = objectUrls.get(trackId);
  if (u) {
    URL.revokeObjectURL(u);
    objectUrls.delete(trackId);
  }
}

async function storeSnapshot(res: PinsResponse): Promise<void> {
  await setMeta(PINS, { pins: res.pins, tracks: res.tracks, total_bytes: res.total_bytes } satisfies PinsSnapshot);
  useDownloads.getState().setPins(res.pins);
}

/** Fetch the pin list from the server and download/remove files to match. */
export async function refreshPins(): Promise<void> {
  if (isOffline()) return;
  try {
    const res = await api.sync.pins();
    await storeSnapshot(res);
    void reconcile();
  } catch (e) {
    console.warn("pins refresh failed", e);
  }
}

async function currentPins(): Promise<DevicePin[]> {
  return (await getMeta<PinsSnapshot>(PINS))?.pins ?? useDownloads.getState().pins;
}

export function isPinned(type: EntityType, id: string): boolean {
  return useDownloads.getState().pins.some((p) => p.entity_type === type && p.entity_id === id);
}

export async function pin(type: EntityType, id: string, quality?: StreamQuality): Promise<void> {
  const q = quality ?? useAuth.getState().deviceSettings().offline_quality;
  const pins = (await currentPins()).filter((p) => !(p.entity_type === type && p.entity_id === id));
  const next: DevicePin[] = [...pins, { entity_type: type, entity_id: id, quality: q }];
  useDownloads.getState().setPins(next);
  if (isOffline()) {
    await enqueue({ action: "pin", pin: { entity_type: type, entity_id: id, quality: q } });
    toast("Will download when back online");
    return;
  }
  try {
    const res = await api.sync.setPins({ pins: next });
    await storeSnapshot(res);
    toast.success("Downloading for offline listening");
    void reconcile();
  } catch (e) {
    toast.error(`Could not pin: ${errorMessage(e)}`);
  }
}

export async function unpin(type: EntityType, id: string): Promise<void> {
  const next = (await currentPins()).filter((p) => pinKey(p) !== `${type}:${id}`);
  useDownloads.getState().setPins(next);
  if (isOffline()) {
    await enqueue({ action: "unpin", entity_type: type, entity_id: id });
    return;
  }
  try {
    const res = await api.sync.setPins({ pins: next });
    await storeSnapshot(res);
    void reconcile();
  } catch (e) {
    toast.error(`Could not unpin: ${errorMessage(e)}`);
  }
}

async function downloadOne(t: OfflineTrack): Promise<void> {
  const store = useDownloads.getState();
  store.setActive(t.track_id, { loaded: 0, total: t.size_bytes ?? 0 });
  try {
    const res = await fetch(downloadUrl(t.track_id, t.quality), { credentials: "include" });
    if (!res.ok || !res.body) throw new Error(`HTTP ${res.status}`);
    const total = Number(res.headers.get("content-length")) || t.size_bytes || 0;
    const reader = res.body.getReader();
    const chunks: BlobPart[] = [];
    let loaded = 0;
    let lastTick = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value as Uint8Array<ArrayBuffer>);
      loaded += value.byteLength;
      if (Date.now() - lastTick > 250) {
        lastTick = Date.now();
        store.setActive(t.track_id, { loaded, total });
      }
    }
    const mime = res.headers.get("content-type") ?? "audio/mpeg";
    const blob = new Blob(chunks, { type: mime });
    const prev = await db.downloads.get(t.track_id);
    await db.downloads.put({
      trackId: t.track_id,
      quality: t.quality,
      etag: res.headers.get("etag")?.replace(/"/g, "") || t.etag,
      size: blob.size,
      codec: t.codec,
      mime,
      blob,
      updatedAt: Date.now(),
    });
    releaseUrl(t.track_id);
    if (prev) store.markRemoved(t.track_id, prev.size);
    store.markDownloaded(t.track_id, blob.size);
    store.setFailed(t.track_id, null);
  } catch (e) {
    store.setFailed(t.track_id, errorMessage(e));
  } finally {
    store.setActive(t.track_id, null);
  }
}

/** Make local storage match the pinned track list. */
export async function reconcile(): Promise<void> {
  if (running) {
    rerun = true;
    return;
  }
  running = true;
  try {
    do {
      rerun = false;
      const snap = await getMeta<PinsSnapshot>(PINS);
      if (!snap) return;
      const wanted = new Map(snap.tracks.map((t) => [t.track_id, t]));
      const existing = await db.downloads.toArray();
      const store = useDownloads.getState();
      for (const row of existing) {
        const want = wanted.get(row.trackId);
        if (!want) {
          await db.downloads.delete(row.trackId);
          releaseUrl(row.trackId);
          store.markRemoved(row.trackId, row.size);
        }
      }
      const have = new Map(existing.map((r) => [r.trackId, r]));
      const todo = snap.tracks.filter((t) => {
        const h = have.get(t.track_id);
        return !h || h.etag !== t.etag || h.quality !== t.quality;
      });
      if (todo.length && navigator.storage?.persist) void navigator.storage.persist();
      store.setPending(todo.length);
      let i = 0;
      const worker = async () => {
        while (i < todo.length && !isOffline()) {
          const t = todo[i++];
          await downloadOne(t);
          store.setPending(Math.max(0, todo.length - i));
        }
      };
      await Promise.all(Array.from({ length: CONCURRENCY }, worker));
      store.setPending(0);
    } while (rerun);
  } finally {
    running = false;
  }
}

export async function removeAllDownloads(): Promise<void> {
  const pins = await currentPins();
  for (const p of pins) await unpin(p.entity_type, p.entity_id);
  await db.downloads.clear();
  for (const id of [...objectUrls.keys()]) releaseUrl(id);
  useDownloads.getState().setDownloaded([], 0);
}

export async function storageEstimate(): Promise<{ usage: number; quota: number } | null> {
  if (!navigator.storage?.estimate) return null;
  const e = await navigator.storage.estimate();
  return { usage: e.usage ?? 0, quota: e.quota ?? 0 };
}
