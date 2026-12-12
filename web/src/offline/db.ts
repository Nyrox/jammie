import Dexie, { type Table } from "dexie";
import type {
  AlbumSync,
  ArtistSync,
  DevicePin,
  OfflineTrack,
  PlaylistDetail,
  StreamQuality,
  SyncOp,
  TagRef,
  TrackSync,
} from "@/api/types";

export interface ArtistRow {
  id: string;
  sort: string;
  data: ArtistSync;
}
export interface AlbumRow {
  id: string;
  sort: string;
  added: number;
  artistIds: string[];
  data: AlbumSync;
}
export interface TrackRow {
  id: string;
  albumId: string;
  data: TrackSync;
}
export interface PlaylistRow {
  id: string;
  data: PlaylistDetail;
}
export interface TagRow {
  id: string;
  data: TagRef;
}
export interface OutboxRow {
  seq?: number;
  op: SyncOp;
  attempts: number;
  lastError?: string | null;
}
export interface DownloadRow {
  trackId: string;
  quality: StreamQuality;
  etag: string;
  size: number;
  codec: string | null;
  mime: string;
  blob: Blob;
  updatedAt: number;
}
export interface MetaRow {
  key: string;
  value: unknown;
}

export class JammieDB extends Dexie {
  meta!: Table<MetaRow, string>;
  artists!: Table<ArtistRow, string>;
  albums!: Table<AlbumRow, string>;
  tracks!: Table<TrackRow, string>;
  playlists!: Table<PlaylistRow, string>;
  tags!: Table<TagRow, string>;
  outbox!: Table<OutboxRow, number>;
  downloads!: Table<DownloadRow, string>;

  constructor() {
    super("jammie");
    this.version(1).stores({
      meta: "&key",
      artists: "&id, sort",
      albums: "&id, sort, added, *artistIds",
      tracks: "&id, albumId",
      playlists: "&id",
      tags: "&id",
      outbox: "++seq",
      downloads: "&trackId, updatedAt",
    });
  }
}

export const db = new JammieDB();

export async function getMeta<T>(key: string): Promise<T | undefined> {
  const row = await db.meta.get(key);
  return row?.value as T | undefined;
}

export async function setMeta(key: string, value: unknown): Promise<void> {
  await db.meta.put({ key, value });
}

export interface PinsSnapshot {
  pins: DevicePin[];
  tracks: OfflineTrack[];
  total_bytes: number;
}

/** Wipe all local data (logout / different server). */
export async function resetLocalData(): Promise<void> {
  await Promise.all([
    db.meta.clear(),
    db.artists.clear(),
    db.albums.clear(),
    db.tracks.clear(),
    db.playlists.clear(),
    db.tags.clear(),
    db.outbox.clear(),
    db.downloads.clear(),
  ]);
}
