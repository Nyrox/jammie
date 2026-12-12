// Read-only views of the synced library in IndexedDB, used when the server is unreachable.
import type {
  AlbumDetail,
  AlbumSummary,
  ArtistSummary,
  GenreWeight,
  PlaylistDetail,
  PlaylistSummary,
  TrackSummary,
} from "@/api/types";
import { db } from "./db";

const collator = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

function matches(text: string, q: string): boolean {
  if (!q) return true;
  const hay = text.normalize("NFKC").toLocaleLowerCase();
  return q
    .normalize("NFKC")
    .toLocaleLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

export interface OfflineFilter {
  q?: string;
  /** Only entities with at least one downloaded track. */
  downloadedOnly?: Set<string> | null;
}

export async function offlineAlbums(f: OfflineFilter = {}, sort: "title" | "artist" | "year" | "added" = "added"): Promise<AlbumSummary[]> {
  const rows = await db.albums.toArray();
  let albums = rows.filter((r) => matches(`${r.data.album.title} ${r.data.album.artist_credit}`, f.q ?? ""));
  if (f.downloadedOnly) albums = albums.filter((r) => r.data.track_ids.some((t) => f.downloadedOnly!.has(t)));
  const list = albums.map((r) => r.data.album);
  if (sort === "added") list.sort((a, b) => b.added_at - a.added_at);
  else if (sort === "year") list.sort((a, b) => (b.year ?? 0) - (a.year ?? 0));
  else if (sort === "artist") list.sort((a, b) => collator.compare(a.artist_credit, b.artist_credit) || collator.compare(a.title, b.title));
  else list.sort((a, b) => collator.compare(a.title, b.title));
  return list;
}

export async function offlineArtists(f: OfflineFilter = {}): Promise<ArtistSummary[]> {
  const rows = await db.artists.orderBy("sort").toArray();
  let list = rows.map((r) => r.data.artist).filter((a) => matches(a.name, f.q ?? ""));
  if (f.downloadedOnly) {
    const albums = await db.albums.toArray();
    const keep = new Set<string>();
    for (const a of albums)
      if (a.data.track_ids.some((t) => f.downloadedOnly!.has(t))) for (const id of a.artistIds) keep.add(id);
    list = list.filter((a) => keep.has(a.id));
  }
  return list;
}

export async function offlineTracks(f: OfflineFilter = {}): Promise<TrackSummary[]> {
  const rows = f.downloadedOnly ? await db.tracks.bulkGet([...f.downloadedOnly]) : await db.tracks.toArray();
  return rows
    .filter((r): r is NonNullable<typeof r> => !!r)
    .map((r) => r.data.track)
    .filter((t) => matches(`${t.title} ${t.artist_credit} ${t.album_title}`, f.q ?? ""))
    .sort(
      (a, b) =>
        collator.compare(a.album_artist_credit, b.album_artist_credit) ||
        collator.compare(a.album_title, b.album_title) ||
        a.disc_number - b.disc_number ||
        (a.track_number ?? 0) - (b.track_number ?? 0),
    );
}

const EMPTY_STATS = { play_count: 0, skip_count: 0, ms_played: 0, first_played_at: null, last_played_at: null };

export async function offlineAlbum(id: string): Promise<AlbumDetail | null> {
  const row = await db.albums.get(id);
  if (!row) return null;
  const tracks = (await db.tracks.where("albumId").equals(id).toArray())
    .map((r) => r.data.track)
    .sort((a, b) => a.disc_number - b.disc_number || (a.track_number ?? 0) - (b.track_number ?? 0));
  const discs = new Map<number, TrackSummary[]>();
  for (const t of tracks) discs.set(t.disc_number, [...(discs.get(t.disc_number) ?? []), t]);
  const genres: GenreWeight[] = row.data.genres.map((g) => ({ ...g, weight: 1, sources: [] }));
  return {
    album: row.data.album,
    secondary_types: [],
    label: null,
    catalog_number: null,
    country: null,
    comment: null,
    mb_release_group_id: null,
    mb_release_id: null,
    discs: [...discs.entries()].map(([number, tracks]) => ({ number, title: null, tracks })),
    genres,
    tags: row.data.tags,
    links: [],
    editions: [],
    missing_tracks: [],
    more_by_artist: [],
    stats: EMPTY_STATS,
    overrides: [],
    provenance: {},
  };
}

export async function offlineArtist(id: string): Promise<{ artist: ArtistSummary; albums: AlbumSummary[] } | null> {
  const row = await db.artists.get(id);
  if (!row) return null;
  const albums = (await db.albums.where("artistIds").equals(id).toArray())
    .map((r) => r.data.album)
    .sort((a, b) => (b.year ?? 0) - (a.year ?? 0));
  return { artist: row.data.artist, albums };
}

export async function offlinePlaylists(): Promise<PlaylistSummary[]> {
  const rows = await db.playlists.toArray();
  return rows.map((r) => r.data.playlist).sort((a, b) => b.updated_at - a.updated_at);
}

export async function offlinePlaylist(id: string): Promise<PlaylistDetail | null> {
  return (await db.playlists.get(id))?.data ?? null;
}
