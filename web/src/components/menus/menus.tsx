import { useNavigate } from "react-router";
import { toastFor } from "@/lib/notify";
import {
  Album,
  Copy,
  CloudDownload,
  Download,
  FileArchive,
  Heart,
  HeartOff,
  ListEnd,
  ListPlus,
  ListStart,
  Pencil,
  Play,
  Radio,
  ScanSearch,
  Shuffle,
  Tags,
  Trash2,
  User,
  Search,
  ExternalLink,
  ListMusic,
  Pin,
  PinOff,
  Library,
  Link2,
  Music,
  Sparkles,
} from "lucide-react";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities } from "@/api/queryClient";
import { albumZipUrl } from "@/api/urls";
import type { AlbumSummary, ArtistSummary, MixSummary, PlaylistSummary, RemoteAlbum, RemoteProvider, RemoteTrack, TrackSummary } from "@/api/types";
import { deletePlaylist, setLoved, updatePlaylist } from "@/offline/actions";
import { isPinned, pin, unpin } from "@/offline/downloads";
import { albumTrackList, artistTrackList, playAlbum, playArtist, playList, playPlaylist, playRemote, startRadio } from "@/lib/playback";
import { useDownloads } from "@/stores/downloads";
import { confirmAction, useUi, type MenuItem } from "@/stores/ui";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { acquire } from "@/components/remote/acquire";
import { openAlbumByName, openArtistByName, playNamedArtist } from "@/components/remote/RemoteItems";
import { notInterestedArtistItems } from "@/lib/notInterested";
import { plural } from "@/lib/format";
import { matchFor } from "@/stores/matches";
import { openBulkTags } from "./BulkTagDialog";
import { ProviderBadge } from "@/components/library/Badges";
const toast = toastFor("library");

/** An artist known by name, and where it is if known: in the library, or on a provider. */
export interface NamedArtist {
  name: string;
  library_artist_id?: string | null;
  provider?: RemoteProvider;
  id?: string;
  url?: string | null;
}

const sep: MenuItem = { separator: true };

function copyText(text: string) {
  void navigator.clipboard.writeText(text).then(
    () => toast.success("Copied", { description: text }),
    () => toast.error("Couldn't copy"),
  );
}

function copyItem(name: string): MenuItem {
  return { label: "Copy name", icon: <Copy className="size-4" />, onSelect: () => copyText(name) };
}

function copyUrlItem(url: string): MenuItem {
  return { label: "Copy source URL", icon: <Link2 className="size-4" />, onSelect: () => copyText(url) };
}
const icon = "size-4";

/** "Go to artist", one per credited artist (named when there are several). */
function goToArtists(artists: { name: string; go: () => void }[]): MenuItem[] {
  const list = artists.slice(0, 3);
  return list.map((a) => ({ label: "Go to artist", icon: <User className={icon} />, hint: list.length > 1 ? a.name : undefined, onSelect: a.go }));
}

/** What deleting from the library does (one wording wherever deleting starts). */
export const deleteMessage = (what: string) => `${what} will be removed from the library. Stored files that no other song uses are deleted too.`;

function confirmDelete(title: string, what: string): Promise<boolean> {
  return confirmAction({
    title,
    message: deleteMessage(what),
    confirmLabel: "Delete",
    danger: true,
  });
}

export interface MenuOptions {
  /** Include Play / Play next / Add to queue (off where the item already is in the queue). */
  playback?: boolean;
  /** Where a library song comes from online (offers "Copy source URL"). */
  sourceUrl?: string | null;
}

export function useMenus() {
  const navigate = useNavigate();
  const ui = useUi.getState;
  // Subscribe so pinned state is fresh when menus are built.
  useDownloads((s) => s.pins);

  const trackItems = (tracks: TrackSummary[], extra: MenuItem[] = [], { playback = true, sourceUrl }: MenuOptions = {}): MenuItem[] => {
    const single = tracks.length === 1 ? tracks[0] : null;
    const items: MenuItem[] = [
      ...(playback
        ? [
            { label: "Play", icon: <Play className={icon} />, onSelect: () => playList(tracks, "now", null) },
            { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => playList(tracks, "next", null) },
            { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => playList(tracks, "end", null) },
          ]
        : []),
      {
        label: "Add to playlist…",
        icon: <ListPlus className={icon} />,
        onSelect: () => ui().openAddToPlaylist({ tracks, remote: [] }),
      },
      {
        label: single ? "Start radio" : "Start radio from these",
        icon: <Radio className={icon} />,
        onSelect: () =>
          void startRadio(
            tracks.slice(0, 5).map((t) => ({ kind: "track", id: t.id })),
            {},
            single?.title,
            tracks[0],
          ),
      },
      ...extra,
      sep,
    ];
    if (single) {
      items.push(
        { label: "Go to song", icon: <Music className={icon} />, onSelect: () => navigate(`/tracks/${single.id}`) },
        { label: "Go to album", icon: <Album className={icon} />, onSelect: () => navigate(`/albums/${single.album_id}`) },
        ...goToArtists(single.artists.filter((a) => a.id).map((a) => ({ name: a.name, go: () => navigate(`/artists/${a.id}`) }))),
        copyItem(single.title),
        ...(sourceUrl ? [copyUrlItem(sourceUrl)] : []),
        sep,
        single.loved
          ? { label: "Unlove", icon: <HeartOff className={icon} />, onSelect: () => void setLoved("track", single.id, false) }
          : { label: "Love", icon: <Heart className={icon} />, onSelect: () => void setLoved("track", single.id, true) },
        {
          label: "Edit tags…",
          icon: <Tags className={icon} />,
          onSelect: () => ui().openTagEditor({ entity: "track", id: single.id, label: single.title, tags: [] }),
        },
        isPinned("track", single.id)
          ? { label: "Remove download", icon: <CloudDownload className={icon} />, onSelect: () => void unpin("track", single.id) }
          : { label: "Download for offline", icon: <Download className={icon} />, onSelect: () => void pin("track", single.id) },
        {
          label: "Edit metadata…",
          icon: <Pencil className={icon} />,
          onSelect: () => ui().openEdit({ kind: "track", id: single.id }),
        },
        sep,
        {
          label: "Delete from library…",
          danger: true,
          icon: <Trash2 className={icon} />,
          onSelect: async () => {
            if (!(await confirmDelete("Delete song?", `“${single.title}”`))) return;
            try {
              await api.tracks.remove(single.id, true);
              invalidateEntities(["track", "album"]);
              toast.success("Song deleted");
            } catch (e) {
              toast.error(errorMessage(e));
            }
          },
        },
      );
    } else {
      // The same actions as for one track, applied to the whole selection.
      const n = tracks.length;
      const allLoved = tracks.every((t) => t.loved);
      const allPinned = tracks.every((t) => isPinned("track", t.id));
      items.push(
        allLoved
          ? { label: `Unlove ${n} songs`, icon: <HeartOff className={icon} />, onSelect: () => tracks.forEach((t) => void setLoved("track", t.id, false)) }
          : { label: `Love ${n} songs`, icon: <Heart className={icon} />, onSelect: () => tracks.forEach((t) => !t.loved && void setLoved("track", t.id, true)) },
        allPinned
          ? { label: "Remove download", icon: <CloudDownload className={icon} />, onSelect: () => tracks.forEach((t) => void unpin("track", t.id)) }
          : { label: "Download for offline", icon: <Download className={icon} />, onSelect: () => tracks.forEach((t) => void pin("track", t.id)) },
        { label: "Edit tags…", icon: <Tags className={icon} />, onSelect: () => openBulkTags(tracks) },
        {
          label: `Edit ${n} songs…`,
          icon: <Pencil className={icon} />,
          onSelect: () => ui().openEdit({ kind: "tracks", tracks }),
        },
        sep,
        {
          label: `Delete ${n} songs from library…`,
          danger: true,
          icon: <Trash2 className={icon} />,
          onSelect: async () => {
            if (!(await confirmDelete(`Delete ${n} songs?`, `${n} songs`))) return;
            const results = await Promise.allSettled(tracks.map((t) => api.tracks.remove(t.id, true)));
            invalidateEntities(["track", "album"]);
            const failed = results.filter((r) => r.status === "rejected").length;
            if (failed) toast.error(`${n - failed} deleted, ${failed} failed`);
            else toast.success(`${n} songs deleted`);
          },
        },
      );
    }
    return items;
  };

  const albumItems = (a: AlbumSummary): MenuItem[] => [
    { label: "Play", icon: <Play className={icon} />, onSelect: () => void playAlbum(a.id, "now") },
    { label: "Shuffle", icon: <Shuffle className={icon} />, onSelect: () => void playAlbum(a.id, "now", true) },
    { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => void playAlbum(a.id, "next") },
    { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => void playAlbum(a.id, "end") },
    {
      label: "Add to playlist…",
      icon: <ListPlus className={icon} />,
      onSelect: async () => ui().openAddToPlaylist({ tracks: await albumTrackList(a.id), remote: [] }),
    },
    {
      label: "Start radio",
      icon: <Radio className={icon} />,
      onSelect: () => void startRadio([{ kind: "album", id: a.id }], {}, a.title),
    },
    sep,
    { label: "Go to album", icon: <Album className={icon} />, onSelect: () => navigate(`/albums/${a.id}`) },
    ...a.artists
      .filter((x) => x.id)
      .slice(0, 3)
      .map((x) => ({ label: `Go to ${x.name}`, icon: <User className={icon} />, onSelect: () => navigate(`/artists/${x.id}`) })),
    copyItem(a.title),
    sep,
    a.loved
      ? { label: "Unlove", icon: <HeartOff className={icon} />, onSelect: () => void setLoved("album", a.id, false) }
      : { label: "Love", icon: <Heart className={icon} />, onSelect: () => void setLoved("album", a.id, true) },
    {
      label: "Edit tags…",
      icon: <Tags className={icon} />,
      onSelect: () => ui().openTagEditor({ entity: "album", id: a.id, label: a.title, tags: [] }),
    },
    isPinned("album", a.id)
      ? { label: "Remove download", icon: <CloudDownload className={icon} />, onSelect: () => void unpin("album", a.id) }
      : { label: "Download for offline", icon: <Download className={icon} />, onSelect: () => void pin("album", a.id) },
    {
      label: "Download as zip",
      icon: <FileArchive className={icon} />,
      onSelect: () => window.open(albumZipUrl(a.id), "_blank"),
    },
    { label: "Edit metadata…", icon: <Pencil className={icon} />, onSelect: () => ui().openEdit({ kind: "album", id: a.id }) },
    {
      label: "Identify (MusicBrainz)…",
      icon: <ScanSearch className={icon} />,
      onSelect: () => navigate(`/albums/${a.id}?identify=1`),
    },
    sep,
    {
      label: "Delete album…",
      danger: true,
      icon: <Trash2 className={icon} />,
      onSelect: async () => {
        if (!(await confirmDelete("Delete album?", `“${a.title}” and its ${plural(a.track_count, "song")}`))) return;
        try {
          await api.albums.remove(a.id, true);
          invalidateEntities(["album", "track", "artist"]);
          toast.success("Album deleted");
        } catch (e) {
          toast.error(errorMessage(e));
        }
      },
    },
  ];

  const artistItems = (a: ArtistSummary): MenuItem[] => [
    { label: "Play", icon: <Play className={icon} />, onSelect: () => void playArtist(a.id, "now", false) },
    { label: "Shuffle", icon: <Shuffle className={icon} />, onSelect: () => void playArtist(a.id, "now", true) },
    { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => void playArtist(a.id, "next") },
    { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => void playArtist(a.id, "end") },
    {
      label: "Add to playlist…",
      icon: <ListPlus className={icon} />,
      onSelect: async () => ui().openAddToPlaylist({ tracks: await artistTrackList(a.id), remote: [] }),
    },
    {
      label: "Start radio",
      icon: <Radio className={icon} />,
      onSelect: () => void startRadio([{ kind: "artist", id: a.id }], {}, a.name),
    },
    sep,
    { label: "Go to artist", icon: <User className={icon} />, onSelect: () => navigate(`/artists/${a.id}`) },
    copyItem(a.name),
    a.loved
      ? { label: "Unlove", icon: <HeartOff className={icon} />, onSelect: () => void setLoved("artist", a.id, false) }
      : { label: "Love", icon: <Heart className={icon} />, onSelect: () => void setLoved("artist", a.id, true) },
    {
      label: "Edit tags…",
      icon: <Tags className={icon} />,
      onSelect: () => ui().openTagEditor({ entity: "artist", id: a.id, label: a.name, tags: [] }),
    },
    isPinned("artist", a.id)
      ? { label: "Remove download", icon: <CloudDownload className={icon} />, onSelect: () => void unpin("artist", a.id) }
      : { label: "Download for offline", icon: <Download className={icon} />, onSelect: () => void pin("artist", a.id) },
    { label: "Edit metadata…", icon: <Pencil className={icon} />, onSelect: () => ui().openEdit({ kind: "artist", id: a.id }) },
    {
      label: "Search online",
      icon: <Search className={icon} />,
      onSelect: () => navigate(`/search?tab=remote&q=${encodeURIComponent(a.name)}`),
    },
  ];

  const remoteItems = (tracks: RemoteTrack[], download?: () => void, { playback = true }: MenuOptions = {}, extra: MenuItem[] = []): MenuItem[] => {
    const single = tracks.length === 1 ? tracks[0] : null;
    // What matching found out (queue songs are matched as they're queued): the library's copy
    // from any source, or a source ranked higher in the settings to download from.
    const match = matchFor(single);
    const lib = match?.library ?? null;
    const libId = single?.library_track_id ?? lib?.id ?? null;
    const preferred = !libId && match?.preferred ? match.preferred : null;
    // Every online song not in the library can be downloaded, wherever its menu opens.
    const onDownload = single && libId ? undefined : (download ?? (single ? () => void acquire(single.provider, "track", single.id, single.title) : undefined));
    return [
      ...(playback
        ? [
            { label: "Play", icon: <Play className={icon} />, onSelect: () => playRemote(tracks, "now") },
            { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => playRemote(tracks, "next") },
            { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => playRemote(tracks, "end") },
          ]
        : []),
      {
        label: "Add to playlist…",
        icon: <ListPlus className={icon} />,
        onSelect: () => ui().openAddToPlaylist({ tracks: [], remote: tracks }),
      },
      // Radio replaces the queue, so it belongs in queue and player menus too (unlike Play / Add to queue).
      {
        label: single ? "Start radio" : "Start radio from these",
        icon: <Radio className={icon} />,
        onSelect: () =>
          void startRadio([], { similar_to: tracks.slice(0, 5).map((t) => ({ title: t.title, artist: t.artist })) }, single?.title, tracks.find((t) => t.streamable) ?? tracks[0]),
      },
      ...extra,
      sep,
      ...(onDownload
        ? [{ label: "Download to library", icon: <Download className={icon} />, hint: single ? <ProviderBadge provider={single.provider} /> : undefined, onSelect: onDownload }]
        : []),
      ...(preferred
        ? [
            {
              label: "Download from preferred source",
              icon: <Sparkles className={icon} />,
              hint: <ProviderBadge provider={preferred.provider} />,
              onSelect: () => void acquire(preferred.provider, "track", preferred.id, preferred.title),
            },
          ]
        : []),
      ...(libId ? [{ label: "Go to song", icon: <Music className={icon} />, onSelect: () => navigate(`/tracks/${libId}`) }] : []),
      ...(single && lib
        ? [{ label: "Go to album", icon: <Album className={icon} />, onSelect: () => navigate(`/albums/${lib.album_id}`) }]
        : single && (single.album_id || single.album)
          ? [
              {
                label: "Go to album",
                icon: <Album className={icon} />,
                onSelect: () =>
                  single.album
                    ? void openAlbumByName(single.artist, single.album, navigate)
                    : navigate(`/remote/${single.provider}/albums/${encodeURIComponent(single.album_id!)}`),
              },
            ]
          : []),
      ...(single && lib && lib.artists.some((a) => a.id)
        ? goToArtists(lib.artists.filter((a) => a.id).map((a) => ({ name: a.name, go: () => navigate(`/artists/${a.id}`) })))
        : single
          ? goToArtists((single.artists.length ? single.artists : [single.artist]).map((name) => ({ name, go: () => void openArtistByName(single.provider, name, navigate) })))
          : []),
      ...(single ? [copyItem(single.title), copyUrlItem(single.url)] : []),
      ...(single
        ? [
            { label: "Open source page", icon: <ExternalLink className={icon} />, onSelect: () => window.open(single.url, "_blank", "noopener") },
          ]
        : []),
    ];
  };

  const playlistItems = (p: PlaylistSummary): MenuItem[] => [
    { label: "Play", icon: <Play className={icon} />, onSelect: () => void playPlaylist(p.id, "now", false) },
    { label: "Shuffle", icon: <Shuffle className={icon} />, onSelect: () => void playPlaylist(p.id, "now", true) },
    { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => void playPlaylist(p.id, "next") },
    { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => void playPlaylist(p.id, "end") },
    {
      label: "Add to playlist…",
      icon: <ListPlus className={icon} />,
      onSelect: async () => {
        const items = (await api.playlists.get(p.id)).items;
        ui().openAddToPlaylist({
          tracks: items.flatMap((it) => (it.track ? [it.track] : [])),
          remote: items.flatMap((it) => (!it.track && it.remote ? [it.remote] : [])),
        });
      },
    },
    {
      label: "Start radio",
      icon: <Radio className={icon} />,
      onSelect: () => void startRadio([{ kind: "playlist", id: p.id }], {}, p.name),
    },
    sep,
    { label: "Go to playlist", icon: <ListMusic className={icon} />, onSelect: () => navigate(`/playlists/${p.id}`) },
    copyItem(p.name),
    { label: "Edit details…", icon: <Pencil className={icon} />, onSelect: () => navigate(`/playlists/${p.id}?edit=1`) },
    p.pinned
      ? { label: "Unpin from sidebar", icon: <PinOff className={icon} />, onSelect: () => void updatePlaylist(p.id, { pinned: false }) }
      : { label: "Pin to sidebar", icon: <Pin className={icon} />, onSelect: () => void updatePlaylist(p.id, { pinned: true }) },
    isPinned("playlist", p.id)
      ? { label: "Remove download", icon: <CloudDownload className={icon} />, onSelect: () => void unpin("playlist", p.id) }
      : { label: "Download for offline", icon: <Download className={icon} />, onSelect: () => void pin("playlist", p.id) },
    sep,
    {
      label: "Delete playlist…",
      danger: true,
      icon: <Trash2 className={icon} />,
      onSelect: async () => {
        const ok = await confirmAction({
          title: "Delete playlist?",
          message: `“${p.name}” will be deleted. Its songs stay in your library.`,
          confirmLabel: "Delete",
          danger: true,
        });
        if (!ok) return;
        await deletePlaylist(p.id);
        if (window.location.pathname === `/playlists/${p.id}`) navigate("/playlists");
        toast.success("Playlist deleted");
      },
    },
  ];

  const remoteAlbumItems = (a: RemoteAlbum): MenuItem[] => {
    const tracks = async () => (await api.remote.album(a.provider, a.id)).tracks.filter((t) => t.streamable);
    return [
    { label: "Play", icon: <Play className={icon} />, onSelect: async () => playRemote(await tracks(), "now") },
    { label: "Shuffle", icon: <Shuffle className={icon} />, onSelect: async () => playRemote([...(await tracks())].sort(() => Math.random() - 0.5), "now") },
    { label: "Play next", icon: <ListStart className={icon} />, onSelect: async () => playRemote(await tracks(), "next") },
    { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: async () => playRemote(await tracks(), "end") },
    { label: "Add to playlist…", icon: <ListPlus className={icon} />, onSelect: async () => ui().openAddToPlaylist({ tracks: [], remote: await tracks() }) },
    {
      label: "Start radio",
      icon: <Radio className={icon} />,
      onSelect: async () => void startRadio([], { similar_to: (await tracks()).slice(0, 5).map((t) => ({ title: t.title, artist: t.artist })) }, a.title),
    },
    sep,
    {
      label: "Go to album",
      icon: <Album className={icon} />,
      onSelect: () => navigate(`/remote/${a.provider}/albums/${encodeURIComponent(a.id)}`),
    },
    ...(a.library_album_id
      ? [{ label: "Show in library", icon: <Library className={icon} />, onSelect: () => navigate(`/albums/${a.library_album_id}`) }]
      : []),
    ...(a.artist_id
      ? [
          {
            label: `Go to ${a.artist}`,
            icon: <User className={icon} />,
            onSelect: () => navigate(`/remote/${a.provider}/artists/${encodeURIComponent(a.artist_id!)}`),
          },
        ]
      : []),
    copyItem(a.title),
    sep,
    { label: "Download to library", icon: <Download className={icon} />, onSelect: () => void acquire(a.provider, "album", a.id, a.title) },
    { label: "Open source page", icon: <ExternalLink className={icon} />, onSelect: () => window.open(a.url, "_blank", "noopener") },
  ];
  };

  const mixItems = (m: MixSummary): MenuItem[] => [
    { label: "Play", icon: <Play className={icon} />, onSelect: () => void startRadio(m.request.seeds, m.request, m.title) },
    sep,
    copyItem(m.title),
  ];

  const remoteArtistItems = (a: NamedArtist, { recommended = false }: { recommended?: boolean } = {}): MenuItem[] => {
    const open = () => {
      if (a.library_artist_id) navigate(`/artists/${a.library_artist_id}`);
      else if (a.provider && a.id) navigate(`/remote/${a.provider}/artists/${encodeURIComponent(a.id)}`);
      else void openArtistByName(a.provider, a.name, navigate);
    };
    // In the library: its songs; online: its top songs there.
    const libId = a.library_artist_id;
    const top = a.provider && a.id ? async () => (await api.remote.artist(a.provider!, a.id!)).top_tracks.filter((t) => t.streamable) : null;
    const playback: MenuItem[] = libId
      ? [
          { label: "Play", icon: <Play className={icon} />, onSelect: () => void playArtist(libId, "now") },
          { label: "Shuffle", icon: <Shuffle className={icon} />, onSelect: () => void playArtist(libId, "now", true) },
          { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => void playArtist(libId, "next") },
          { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => void playArtist(libId, "end") },
          { label: "Add to playlist…", icon: <ListPlus className={icon} />, onSelect: async () => ui().openAddToPlaylist({ tracks: await artistTrackList(libId), remote: [] }) },
          { label: "Start radio", icon: <Radio className={icon} />, onSelect: () => void startRadio([{ kind: "artist", id: libId }], {}, a.name) },
        ]
      : top
        ? [
            { label: "Play", icon: <Play className={icon} />, onSelect: async () => playRemote(await top(), "now") },
            { label: "Shuffle", icon: <Shuffle className={icon} />, onSelect: async () => playRemote([...(await top())].sort(() => Math.random() - 0.5), "now") },
            { label: "Play next", icon: <ListStart className={icon} />, onSelect: async () => playRemote(await top(), "next") },
            { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: async () => playRemote(await top(), "end") },
            { label: "Add to playlist…", icon: <ListPlus className={icon} />, onSelect: async () => ui().openAddToPlaylist({ tracks: [], remote: await top() }) },
            {
              label: "Start radio",
              icon: <Radio className={icon} />,
              onSelect: async () => void startRadio([], { similar_to: (await top()).slice(0, 5).map((t) => ({ title: t.title, artist: t.artist })) }, a.name),
            },
          ]
        : // Known only by name: found in the library or online on demand.
          [{ label: "Play", icon: <Play className={icon} />, onSelect: () => void playNamedArtist(a) }];
    return [
      ...playback,
      ...(playback.length ? [sep] : []),
      { label: "Go to artist", icon: <User className={icon} />, onSelect: open },
      copyItem(a.name),
      // Known only by name: look it up.
      ...(!libId && !top
        ? [{ label: "Search online", icon: <Search className={icon} />, onSelect: () => navigate(`/search?tab=remote&q=${encodeURIComponent(a.name)}`) }]
        : []),
      ...(a.url ? [{ label: "Open source page", icon: <ExternalLink className={icon} />, onSelect: () => window.open(a.url!, "_blank", "noopener") }] : []),
      ...(recommended ? [sep, ...notInterestedArtistItems(a.name)] : []),
    ];
  };

  return {
    track: (e: React.MouseEvent, tracks: TrackSummary[], extra?: MenuItem[], opts?: MenuOptions) =>
      openMenuAt(e, trackItems(tracks, extra, opts), tracks.length === 1 ? tracks[0].title : `${tracks.length} songs`),
    album: (e: React.MouseEvent, a: AlbumSummary) => openMenuAt(e, albumItems(a), a.title),
    artist: (e: React.MouseEvent, a: ArtistSummary) => openMenuAt(e, artistItems(a), a.name),
    remote: (e: React.MouseEvent, tracks: RemoteTrack[], onDownload?: () => void, opts?: MenuOptions, extra?: MenuItem[]) =>
      openMenuAt(e, remoteItems(tracks, onDownload, opts, extra), tracks.length === 1 ? (matchFor(tracks[0])?.library?.title ?? tracks[0].title) : `${tracks.length} songs`),
    playlist: (e: React.MouseEvent, p: PlaylistSummary) => openMenuAt(e, playlistItems(p), p.name),
    remoteAlbum: (e: React.MouseEvent, a: RemoteAlbum) => openMenuAt(e, remoteAlbumItems(a), a.title),
    /** An artist that may not be in the library (online, or known only by name). */
    remoteArtist: (e: React.MouseEvent, a: NamedArtist, opts?: { recommended?: boolean }) => openMenuAt(e, remoteArtistItems(a, opts), a.name),
    mix: (e: React.MouseEvent, m: MixSummary) => openMenuAt(e, mixItems(m), m.title),
    /** Arbitrary item list (e.g. queue entries that prepend their own actions). */
    open: (e: React.MouseEvent, items: MenuItem[], title?: string) => openMenuAt(e, items, title),
    trackItems,
    remoteItems,
  };
}
