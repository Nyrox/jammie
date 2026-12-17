// Sync engine: pulls the server change feed into IndexedDB and pushes the offline outbox.
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { ApiRequestError, errorMessage } from "@/api/client";
import { invalidateEntities } from "@/api/queryClient";
import type { Change, SyncAction, SyncOp } from "@/api/types";
import { ulid } from "@/lib/ids";
import { useNet, isOffline } from "@/stores/net";
import { db, getMeta, setMeta } from "./db";
const toast = toastFor("activity");

const CURSOR = "sync-cursor";
const PAGE = 500;
let pulling: Promise<void> | null = null;
let pushing: Promise<void> | null = null;

async function applyChanges(changes: Change[]): Promise<void> {
  await db.transaction("rw", [db.artists, db.albums, db.tracks, db.playlists, db.tags], async () => {
    for (const c of changes) {
      if (c.op === "delete") {
        switch (c.entity) {
          case "artist":
            await db.artists.delete(c.id);
            break;
          case "album":
            await db.albums.delete(c.id);
            break;
          case "track":
            await db.tracks.delete(c.id);
            break;
          case "playlist":
            await db.playlists.delete(c.id);
            break;
          case "tag":
            await db.tags.delete(c.id);
            break;
        }
        continue;
      }
      const p = c.payload;
      if (!p) continue;
      switch (p.type) {
        case "artist":
          await db.artists.put({ id: c.id, sort: p.data.artist.sort_name.toLowerCase(), data: p.data });
          break;
        case "album":
          await db.albums.put({
            id: c.id,
            sort: p.data.album.title.toLowerCase(),
            added: p.data.album.added_at,
            artistIds: p.data.album.artists.map((a) => a.id).filter((x): x is string => !!x),
            data: p.data,
          });
          break;
        case "track":
          await db.tracks.put({ id: c.id, albumId: p.data.track.album_id, data: p.data });
          break;
        case "playlist":
          await db.playlists.put({ id: c.id, data: p.data });
          break;
        case "tag":
          await db.tags.put({ id: c.id, data: p.data });
          break;
      }
    }
  });
}

/** Pull all changes since the stored cursor. */
export function pullChanges(): Promise<void> {
  if (pulling) return pulling;
  pulling = (async () => {
    let cursor = (await getMeta<number>(CURSOR)) ?? 0;
    const touched = new Set<string>();
    for (let guard = 0; guard < 10_000; guard++) {
      const res = await api.sync.changes({ since: cursor, limit: PAGE });
      if (res.changes.length) {
        await applyChanges(res.changes);
        for (const c of res.changes) touched.add(c.entity);
      }
      cursor = res.cursor;
      await setMeta(CURSOR, cursor);
      if (!res.has_more) break;
    }
    if (touched.size && cursor > 0) await setMeta("sync-last-entities", [...touched]);
  })().finally(() => {
    pulling = null;
  });
  return pulling;
}

async function refreshOutboxCount(): Promise<void> {
  useNet.getState().setOutboxCount(await db.outbox.count());
}

/** Push queued offline mutations. */
export function pushOutbox(): Promise<void> {
  if (pushing) return pushing;
  pushing = (async () => {
    for (let guard = 0; guard < 100; guard++) {
      const rows = await db.outbox.orderBy("seq").limit(100).toArray();
      if (rows.length === 0) break;
      let res;
      try {
        res = await api.sync.push({ ops: rows.map((r) => r.op) });
      } catch (e) {
        if (e instanceof ApiRequestError && !e.isNetwork && e.status >= 400 && e.status < 500 && e.status !== 401) {
          // The batch itself was rejected; drop ops that keep failing so we never wedge.
          await db.transaction("rw", db.outbox, async () => {
            for (const r of rows) {
              if (r.attempts >= 4) await db.outbox.delete(r.seq!);
              else await db.outbox.update(r.seq!, { attempts: r.attempts + 1, lastError: errorMessage(e) });
            }
          });
        }
        throw e;
      }
      const bySeq = new Map(rows.map((r) => [r.op.op_id, r.seq!]));
      const rejected: string[] = [];
      await db.transaction("rw", db.outbox, async () => {
        for (const r of res.results) {
          const seq = bySeq.get(r.op_id);
          if (seq === undefined) continue;
          if (r.status === "rejected") rejected.push(r.error ?? "rejected");
          await db.outbox.delete(seq);
        }
      });
      if (rejected.length) {
        toast.warning(`${rejected.length} offline change${rejected.length > 1 ? "s" : ""} could not be applied`, {
          description: rejected.slice(0, 3).join("; "),
        });
      }
      invalidateEntities([]);
    }
  })().finally(async () => {
    pushing = null;
    await refreshOutboxCount();
  });
  return pushing;
}

let flushTimer: ReturnType<typeof setTimeout> | undefined;

/** Queue a mutation for the server (applied immediately when online). */
export async function enqueue(action: SyncAction): Promise<void> {
  const op: SyncOp = { op_id: ulid(), at: Date.now(), action };
  await db.outbox.add({ op, attempts: 0 });
  await refreshOutboxCount();
  if (!isOffline()) {
    if (flushTimer) clearTimeout(flushTimer);
    flushTimer = setTimeout(() => void pushOutbox().catch(() => undefined), 400);
  }
}

/** Full sync round: push local changes first, then pull. */
export async function syncNow(): Promise<void> {
  const net = useNet.getState();
  if (isOffline()) return;
  net.setSyncing(true);
  try {
    await pushOutbox();
    await pullChanges();
    net.setSyncing(false);
  } catch (e) {
    net.setSyncing(false, errorMessage(e));
    if (e instanceof ApiRequestError && e.isNetwork) net.setServerReachable(false);
  }
}

export async function initSync(): Promise<void> {
  await refreshOutboxCount();
  void syncNow();
  setInterval(() => void syncNow(), 5 * 60_000);
}
