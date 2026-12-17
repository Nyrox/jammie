// User mutations that must work offline: try the REST endpoint when online, otherwise (or on a
// network failure) queue a SyncOp in the outbox.
import { toastFor } from "@/lib/notify";
import { api, entityPath } from "@/api/endpoints";
import { errorMessage, isNetworkError } from "@/api/client";
import { invalidateEntities, qk, queryClient } from "@/api/queryClient";
import type {
  AddPlaylistItems,
  CreatePlaylist,
  InsertPosition,
  PlayReport,
  PlaylistDetail,
  RemoteTrack,
  SyncAction,
  TrackSummary,
  UpdatePlaylist,
} from "@/api/types";
import { ulid } from "@/lib/ids";
import { isOffline } from "@/stores/net";
import { db } from "./db";
import { enqueue } from "./sync";
const toast = toastFor("library");

type Rateable = "artist" | "album" | "track";

async function run<T>(online: () => Promise<T>, offline: SyncAction, entities: string[]): Promise<T | undefined> {
  if (!isOffline()) {
    try {
      const r = await online();
      invalidateEntities(entities);
      return r;
    } catch (e) {
      if (!isNetworkError(e)) {
        toast.error(errorMessage(e));
        throw e;
      }
    }
  }
  await enqueue(offline);
  return undefined;
}

async function patchLocal(entity: Rateable, id: string, fn: (o: { rating: number | null; loved: boolean }) => void) {
  try {
    if (entity === "track") {
      const row = await db.tracks.get(id);
      if (row) {
        fn(row.data.track);
        await db.tracks.put(row);
      }
    } else if (entity === "album") {
      const row = await db.albums.get(id);
      if (row) {
        fn(row.data.album);
        await db.albums.put(row);
      }
    } else {
      const row = await db.artists.get(id);
      if (row) {
        fn(row.data.artist);
        await db.artists.put(row);
      }
    }
  } catch {
    /* local cache is best effort */
  }
}

export async function setRating(entity: Rateable, id: string, rating: number | null): Promise<void> {
  await patchLocal(entity, id, (o) => (o.rating = rating));
  await run(
    () => api.entity.setRating(entityPath(entity), id, { rating }),
    { action: "set_rating", entity, id, rating },
    [entity],
  );
}

export async function setLoved(entity: Rateable, id: string, loved: boolean): Promise<void> {
  await patchLocal(entity, id, (o) => (o.loved = loved));
  await run(
    () => api.entity.setLoved(entityPath(entity), id, { loved }),
    { action: "set_loved", entity, id, loved },
    [entity],
  );
}

export async function setTags(entity: Rateable, id: string, tags: string[]): Promise<void> {
  await run(() => api.entity.setTags(entityPath(entity), id, { tags }), { action: "set_tags", entity, id, tags }, [
    entity,
    "tag",
  ]);
}

/** Create a playlist; returns its id (client generated, so it works offline too). */
export async function createPlaylist(b: Omit<CreatePlaylist, "id">): Promise<string> {
  const id = ulid();
  const body: CreatePlaylist = { ...b, id };
  const res = await run(() => api.playlists.create(body), { action: "create_playlist", playlist: body }, ["playlist"]);
  if (res) queryClient.setQueryData(qk.playlist(res.playlist.id), res);
  return res?.playlist.id ?? id;
}

export async function updatePlaylist(id: string, patch: UpdatePlaylist): Promise<PlaylistDetail | undefined> {
  return run(() => api.playlists.update(id, patch), { action: "update_playlist", id, patch }, ["playlist"]);
}

export async function deletePlaylist(id: string): Promise<void> {
  await run(() => api.playlists.remove(id), { action: "delete_playlist", id }, ["playlist"]);
}

export async function addToPlaylist(
  playlistId: string,
  tracks: TrackSummary[],
  remote: RemoteTrack[] = [],
  at?: InsertPosition,
): Promise<void> {
  const items: AddPlaylistItems = {
    track_ids: tracks.map((t) => t.id),
    remote,
    at: at ?? { mode: "end" },
    item_ids: [...tracks, ...remote].map(() => ulid()),
  };
  await run(() => api.playlists.addItems(playlistId, items), { action: "add_playlist_items", playlist_id: playlistId, items }, [
    "playlist",
  ]);
}

export async function removeFromPlaylist(playlistId: string, itemIds: string[]): Promise<void> {
  await run(
    () => api.playlists.removeItems(playlistId, { item_ids: itemIds }),
    { action: "remove_playlist_items", playlist_id: playlistId, item_ids: itemIds },
    ["playlist"],
  );
}

export async function movePlaylistItems(playlistId: string, itemIds: string[], at: InsertPosition): Promise<void> {
  const items = { item_ids: itemIds, at };
  await run(
    () => api.playlists.moveItems(playlistId, items),
    { action: "move_playlist_items", playlist_id: playlistId, items },
    ["playlist"],
  );
}

/** Plays always go through the outbox (batched, idempotent, offline-safe). */
export async function reportPlay(p: PlayReport): Promise<void> {
  await enqueue({ action: "report_plays", plays: [p] });
}
