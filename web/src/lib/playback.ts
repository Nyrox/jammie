// High-level playback actions shared by pages, menus and keyboard shortcuts.
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk, queryClient } from "@/api/queryClient";
import type {
  AlbumDetail,
  PlayContext,
  QueueEntry,
  RadioRequest,
  RadioTrack,
  RemoteTrack,
  Seed,
  TrackSummary,
} from "@/api/types";
import { entryFromRemote, entryFromTrack, usePlayer } from "@/stores/player";
import { useRadio } from "@/stores/radio";
import { db } from "@/offline/db";
import { isOffline } from "@/stores/net";
import { seedsId, songKey } from "@/lib/endless";
const toast = toastFor("playback");

export type EnqueueMode = "now" | "next" | "end";

export function albumTracks(a: AlbumDetail): TrackSummary[] {
  return a.discs.flatMap((d) => d.tracks);
}

export async function fetchAlbum(id: string): Promise<AlbumDetail> {
  return queryClient.fetchQuery({ queryKey: qk.album(id), queryFn: () => api.albums.get(id), staleTime: 60_000 });
}

/** Library tracks of an album (falls back to the offline store). */
export async function albumTrackList(id: string): Promise<TrackSummary[]> {
  if (isOffline()) {
    const rows = await db.tracks.where("albumId").equals(id).toArray();
    return rows
      .map((r) => r.data.track)
      .sort((a, b) => a.disc_number - b.disc_number || (a.track_number ?? 0) - (b.track_number ?? 0));
  }
  return albumTracks(await fetchAlbum(id));
}

export function playList(tracks: TrackSummary[], mode: EnqueueMode, context: PlayContext | null, start = 0, shuffle?: boolean) {
  const p = usePlayer.getState();
  if (tracks.length === 0) {
    toast("Nothing to play");
    return;
  }
  if (mode === "now") p.playTracks(tracks, start, context, shuffle === undefined ? undefined : { shuffle });
  else {
    p.enqueue(
      tracks.map((t) => ({ kind: "track" as const, track: t })),
      mode,
    );
    toast.success(mode === "next" ? `Playing next: ${label(tracks)}` : `Added to queue: ${label(tracks)}`);
  }
}

function label(tracks: TrackSummary[]): string {
  return tracks.length === 1 ? tracks[0].title : `${tracks.length} songs`;
}

export async function playAlbum(id: string, mode: EnqueueMode = "now", shuffle?: boolean): Promise<void> {
  try {
    const tracks = await albumTrackList(id);
    playList(tracks, mode, { kind: "album", id }, 0, shuffle);
  } catch (e) {
    toast.error(`Could not play album: ${errorMessage(e)}`);
  }
}

export async function artistTrackList(id: string): Promise<TrackSummary[]> {
  if (isOffline()) {
    const albums = await db.albums.where("artistIds").equals(id).toArray();
    const out: TrackSummary[] = [];
    for (const a of albums) out.push(...(await albumTrackList(a.id)));
    return out;
  }
  const out: TrackSummary[] = [];
  let cursor: string | null = null;
  for (let i = 0; i < 20; i++) {
    const page = await api.artists.tracks(id, { limit: 500, cursor: cursor ?? undefined, sort: "album" });
    out.push(...page.items);
    cursor = page.next_cursor;
    if (!cursor) break;
  }
  return out;
}

export async function playArtist(id: string, mode: EnqueueMode = "now", shuffle?: boolean): Promise<void> {
  try {
    const tracks = await artistTrackList(id);
    playList(tracks, mode, { kind: "artist", id }, 0, shuffle ?? mode === "now");
  } catch (e) {
    toast.error(`Could not play artist: ${errorMessage(e)}`);
  }
}

export async function playPlaylist(id: string, mode: EnqueueMode = "now", shuffle?: boolean, start = 0): Promise<void> {
  try {
    let items;
    if (isOffline()) items = (await db.playlists.get(id))?.data.items ?? [];
    else items = (await queryClient.fetchQuery({ queryKey: qk.playlist(id), queryFn: () => api.playlists.get(id) })).items;
    const entries: QueueEntry[] = [];
    const tracks: TrackSummary[] = [];
    for (const it of items) {
      if (it.track) {
        tracks.push(it.track);
        entries.push(entryFromTrack(it.track));
      } else if (it.remote?.streamable) entries.push(entryFromRemote(it.remote));
    }
    const p = usePlayer.getState();
    p.rememberTracks(tracks);
    if (mode === "now") {
      if (shuffle !== undefined) p.setShuffle(shuffle);
      p.playEntries(entries, start, { kind: "playlist", id });
    } else {
      p.enqueueEntries(entries, mode);
      toast.success(mode === "next" ? "Playlist plays next" : "Playlist added to queue");
    }
  } catch (e) {
    toast.error(`Could not play playlist: ${errorMessage(e)}`);
  }
}

/** A source of this song that can be streamed (the song itself, else the best match elsewhere). */
async function playableCopy(t: RemoteTrack): Promise<RemoteTrack | null> {
  if (t.streamable) return t;
  try {
    const found = await api.remote.resolveTrack({ title: t.title, artist: t.artist, album: t.album ?? undefined, duration_ms: t.duration_ms ?? undefined });
    return found.map((r) => r.track).find((x) => x.streamable && x.provider !== "spotify") ?? null;
  } catch {
    return null;
  }
}

export function playRemote(tracks: RemoteTrack[], mode: EnqueueMode = "now", start = 0): void {
  const playable = tracks.filter((t) => t.streamable);
  if (playable.length === 0) {
    // Not streamable from here (a Spotify result, a Bandcamp album-only track): play the song
    // from a source that can stream it.
    void Promise.all(tracks.slice(0, 50).map(playableCopy)).then((copies) => {
      const found = copies.filter((x): x is RemoteTrack => !!x);
      if (found.length) playRemote(found, mode, 0);
      else toast.error("Can't stream this from any source. Download it to the library instead.");
    });
    return;
  }
  const p = usePlayer.getState();
  if (mode === "now") p.playRemote(playable, Math.min(start, playable.length - 1), { kind: "search", id: null });
  else {
    p.enqueue(
      playable.map((t) => ({ kind: "remote" as const, track: t })),
      mode,
    );
    toast.success(mode === "next" ? "Playing next" : "Added to queue");
  }
}

/** Queue entries for radio tracks (remote ones only when streamable). */
export function radioEntries(tracks: RadioTrack[]): { entries: QueueEntry[]; lib: TrackSummary[] } {
  const entries: QueueEntry[] = [];
  const lib: TrackSummary[] = [];
  for (const t of tracks) {
    if (t.track) {
      lib.push(t.track);
      entries.push(entryFromTrack(t.track));
    } else if (t.remote?.streamable) entries.push(entryFromRemote(t.remote));
  }
  return { entries, lib };
}

/** Ids and a normalised "title|artist" a song is known by, to spot it again from another source. */
function songKeys(t: TrackSummary | RemoteTrack): string[] {
  if ("provider" in t) {
    const keys = [`${t.provider}:${t.id}`, `song:${songKey(t.title, t.artists[0] ?? t.artist)}`];
    if (t.library_track_id) keys.push(`lib:${t.library_track_id}`);
    return keys;
  }
  return [`lib:${t.id}`, `song:${songKey(t.title, t.artists[0]?.name ?? t.artist_credit)}`];
}

function entryKeys(e: QueueEntry, tracks: Record<string, TrackSummary>): string[] {
  if (e.remote) return songKeys(e.remote);
  if (!e.track_id) return [];
  const t = tracks[e.track_id];
  return t ? songKeys(t) : [`lib:${e.track_id}`];
}

/**
 * Generate a radio from seeds and start playing it. `lead` is the song the radio is started
 * from: it plays first (and only once), and if it's already playing it carries on uninterrupted.
 */
export async function startRadio(seeds: Seed[], extra: Partial<RadioRequest> = {}, label?: string, lead?: TrackSummary | RemoteTrack): Promise<void> {
  const id = toast.loading(label ? `Starting ${label} radio…` : "Starting radio…");
  try {
    const req: RadioRequest = { seeds, size: 60, exclude_track_ids: [], ...extra };
    // An online song that can't be streamed (Spotify) leads with a copy from a source that can.
    const [res, first] = await Promise.all([api.radio.generate(req), lead && "provider" in lead ? playableCopy(lead) : (lead ?? null)]);
    useRadio.getState().setLast(res, seeds, req);
    const leadKeys = new Set([...(lead ? songKeys(lead) : []), ...(first ? songKeys(first) : [])]);
    const isLead = (keys: string[]) => keys.some((k) => leadKeys.has(k));
    const rest = res.tracks.filter((t) => !isLead([...(t.track ? songKeys(t.track) : []), ...(t.remote ? songKeys(t.remote) : [])]));
    const p = usePlayer.getState();
    const context: PlayContext = { kind: "radio", id: seedsId(seeds) };
    const cur = p.queue.items[p.queue.index];
    const leadPlaying = !!cur && leadKeys.size > 0 && isLead(entryKeys(cur, p.tracks));
    const leadTrack: RadioTrack[] = first && !leadPlaying ? [{ track: "provider" in first ? null : first, remote: "provider" in first ? first : null, score: 0, reasons: [] }] : [];
    const { entries, lib } = radioEntries([...leadTrack, ...rest]);
    if (entries.length === 0) {
      toast.error("The radio came back empty — try other seeds", { id });
      return;
    }
    p.rememberTracks(lib);
    if (leadPlaying) p.replaceAroundCurrent(entries, context);
    else p.playEntries(entries, 0, context);
    toast.success(res.title, { id, description: `${entries.length + (leadPlaying ? 1 : 0)} songs` });
  } catch (e) {
    toast.error(`Radio failed: ${errorMessage(e)}`, { id });
  }
}

/** Play a radio response that was already generated (Radio page). */
export function playRadioResponse(tracks: RadioTrack[], seeds: Seed[], start = 0, mode: EnqueueMode = "now") {
  const { entries, lib } = radioEntries(tracks);
  const p = usePlayer.getState();
  p.rememberTracks(lib);
  if (mode === "now") p.playEntries(entries, start, { kind: "radio", id: seeds.map((s) => `${s.kind}:${s.id}`).join(",") });
  else p.enqueueEntries(entries, mode);
}
