import { useNavigate } from "react-router";
import { toast } from "sonner";
import {
  Album,
  CloudDownload,
  Disc3,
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
  Info,
  Search,
} from "lucide-react";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities } from "@/api/queryClient";
import { albumZipUrl } from "@/api/urls";
import type { AlbumSummary, ArtistSummary, PlaylistSummary, RemoteTrack, TrackSummary } from "@/api/types";
import { setLoved } from "@/offline/actions";
import { isPinned, pin, unpin } from "@/offline/downloads";
import { albumTrackList, playAlbum, playArtist, playList, playPlaylist, playRemote, startRadio } from "@/lib/playback";
import { useDownloads } from "@/stores/downloads";
import { useUi, type MenuItem } from "@/stores/ui";
import { openMenuAt } from "@/components/ui/ContextMenu";

const sep: MenuItem = { separator: true };
const icon = "size-4";

function confirmDelete(what: string): boolean {
  return window.confirm(`Delete ${what} from the library? Stored files that no other track uses are removed too.`);
}

export function useMenus() {
  const navigate = useNavigate();
  const ui = useUi.getState;
  // Subscribe so pinned state is fresh when menus are built.
  useDownloads((s) => s.pins);

  const trackItems = (tracks: TrackSummary[], extra: MenuItem[] = []): MenuItem[] => {
    const single = tracks.length === 1 ? tracks[0] : null;
    const items: MenuItem[] = [
      { label: "Play", icon: <Play className={icon} />, onSelect: () => playList(tracks, "now", null) },
      { label: "Play next", icon: <ListStart className={icon} />, onSelect: () => playList(tracks, "next", null) },
      { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => playList(tracks, "end", null) },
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
          ),
      },
      ...extra,
      sep,
    ];
    if (single) {
      items.push(
        { label: "Go to album", icon: <Disc3 className={icon} />, onSelect: () => navigate(`/albums/${single.album_id}`) },
        ...single.artists
          .filter((a) => a.id)
          .slice(0, 3)
          .map((a) => ({
            label: `Go to ${a.name}`,
            icon: <User className={icon} />,
            onSelect: () => navigate(`/artists/${a.id}`),
          })),
        { label: "Track details", icon: <Info className={icon} />, onSelect: () => navigate(`/tracks/${single.id}`) },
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
          label: "Delete from library",
          danger: true,
          icon: <Trash2 className={icon} />,
          onSelect: async () => {
            if (!confirmDelete(`"${single.title}"`)) return;
            try {
              await api.tracks.remove(single.id, true);
              invalidateEntities(["track", "album"]);
              toast.success("Track deleted");
            } catch (e) {
              toast.error(errorMessage(e));
            }
          },
        },
      );
    } else {
      items.push(
        {
          label: "Download for offline",
          icon: <Download className={icon} />,
          onSelect: () => tracks.forEach((t) => void pin("track", t.id)),
        },
        {
          label: `Edit ${tracks.length} tracks…`,
          icon: <Pencil className={icon} />,
          onSelect: () => ui().openEdit({ kind: "tracks", tracks }),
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
      label: "Delete album",
      danger: true,
      icon: <Trash2 className={icon} />,
      onSelect: async () => {
        if (!confirmDelete(`the album "${a.title}"`)) return;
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
    { label: "Add to queue", icon: <ListEnd className={icon} />, onSelect: () => void playArtist(a.id, "end") },
    {
      label: "Start artist radio",
      icon: <Radio className={icon} />,
      onSelect: () => void startRadio([{ kind: "artist", id: a.id }], {}, a.name),
    },
    sep,
    { label: "Go to artist", icon: <User className={icon} />, onSelect: () => navigate(`/artists/${a.id}`) },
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
  ];

  const remoteItems = (tracks: RemoteTrack[], onDownload?: () => void): MenuItem[] => {
    const single = tracks.length === 1 ? tracks[0] : null;
    const streamable = tracks.some((t) => t.streamable);
    return [
      { label: "Play", icon: <Play className={icon} />, disabled: !streamable, onSelect: () => playRemote(tracks, "now") },
      { label: "Play next", icon: <ListStart className={icon} />, disabled: !streamable, onSelect: () => playRemote(tracks, "next") },
      { label: "Add to queue", icon: <ListEnd className={icon} />, disabled: !streamable, onSelect: () => playRemote(tracks, "end") },
      {
        label: "Add to playlist…",
        icon: <ListPlus className={icon} />,
        onSelect: () => ui().openAddToPlaylist({ tracks: [], remote: tracks }),
      },
      sep,
      ...(onDownload
        ? [{ label: "Download to library", icon: <Download className={icon} />, onSelect: onDownload }]
        : []),
      ...(single?.library_track_id
        ? [{ label: "Show in library", icon: <Info className={icon} />, onSelect: () => navigate(`/tracks/${single.library_track_id}`) }]
        : []),
      ...(single
        ? [
            {
              label: "Find on other sources",
              icon: <Search className={icon} />,
              onSelect: () => navigate(`/search?tab=remote&q=${encodeURIComponent(`${single.artist} ${single.title}`)}`),
            },
            { label: "Open source page", icon: <Info className={icon} />, onSelect: () => window.open(single.url, "_blank", "noopener") },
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
      label: "Start radio",
      icon: <Radio className={icon} />,
      onSelect: () => void startRadio([{ kind: "playlist", id: p.id }], {}, p.name),
    },
    sep,
    isPinned("playlist", p.id)
      ? { label: "Remove download", icon: <CloudDownload className={icon} />, onSelect: () => void unpin("playlist", p.id) }
      : { label: "Download for offline", icon: <Download className={icon} />, onSelect: () => void pin("playlist", p.id) },
  ];

  return {
    track: (e: React.MouseEvent, tracks: TrackSummary[], extra?: MenuItem[]) =>
      openMenuAt(e, trackItems(tracks, extra), tracks.length === 1 ? tracks[0].title : `${tracks.length} tracks`),
    album: (e: React.MouseEvent, a: AlbumSummary) => openMenuAt(e, albumItems(a), a.title),
    artist: (e: React.MouseEvent, a: ArtistSummary) => openMenuAt(e, artistItems(a), a.name),
    remote: (e: React.MouseEvent, tracks: RemoteTrack[], onDownload?: () => void) =>
      openMenuAt(e, remoteItems(tracks, onDownload), tracks.length === 1 ? tracks[0].title : `${tracks.length} tracks`),
    playlist: (e: React.MouseEvent, p: PlaylistSummary) => openMenuAt(e, playlistItems(p), p.name),
    trackItems,
  };
}
