import { useEffect, useMemo, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  DndContext,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  CloudDownload,
  Download,
  GripVertical,
  ListEnd,
  ListPlus,
  ListStart,
  MoreHorizontal,
  Pencil,
  Pin,
  PinOff,
  Plus,
  Play,
  Radio,
  RefreshCw,
  Shuffle,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { PlaylistDetail, PlaylistItem, QueueEntry, RadioTrack, TrackSort, TrackSummary } from "@/api/types";
import { formatDuration, formatLongDuration, plural, relativeTime } from "@/lib/format";
import { playPlaylist, startRadio } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { entryFromRemote, entryFromTrack, usePlayer } from "@/stores/player";
import { useDownloads } from "@/stores/downloads";
import { addToPlaylist, deletePlaylist, movePlaylistItems, removeFromPlaylist, updatePlaylist } from "@/offline/actions";
import { pin, unpin } from "@/offline/downloads";
import { offlinePlaylist } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { Mosaic } from "@/components/library/Mixes";
import { NowPlayingEq, useIsCurrent } from "@/components/library/TrackList";
import { FilterBox } from "@/components/library/ListControls";
import { ProviderBadge, QualityBadge } from "@/components/library/Badges";
import { useMenus } from "@/components/menus/menus";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { remoteAlbumPath } from "@/components/remote/RemoteItems";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
import { useUi } from "@/stores/ui";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog, Dialog } from "@/components/ui/Dialog";
import { Field, Select, TextArea, TextInput } from "@/components/ui/Inputs";
import { Cover, Empty, ErrorState, Loading, Section } from "@/components/ui/Misc";

export function PlaylistPage() {
  const { id = "" } = useParams();
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.playlist(id), queryFn: () => api.playlists.get(id), enabled: !offline });
  const off = useLiveQuery(() => offlinePlaylist(id), [id], offline);
  const data = offline ? off : q.data;
  if (!offline && q.isPending) return <Loading />;
  if (!offline && q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  if (offline && off === undefined) return <Loading />;
  if (!data) return <Empty title="Playlist not available offline" />;
  return <PlaylistView key={data.playlist.id} d={data} />;
}

function itemTitle(it: PlaylistItem): string {
  return it.track?.title ?? it.remote?.title ?? "Unavailable";
}

function PlaylistView({ d }: { d: PlaylistDetail }) {
  const p = d.playlist;
  const qc = useQueryClient();
  const navigate = useNavigate();
  const offline = useOffline();
  const [items, setItems] = useState(d.items);
  const [dialog, setDialog] = useState<null | "edit" | "delete">(null);
  const [regenerating, setRegenerating] = useState(false);
  useEffect(() => setItems(d.items), [d.items]);
  const pinned = useDownloads((s) => s.pins.some((x) => x.entity_type === "playlist" && x.entity_id === p.id));
  const manual = p.kind === "manual";
  const ctx = useMemo(() => ({ kind: "playlist", id: p.id }), [p.id]);

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const playFrom = (index: number, shuffle?: boolean) => {
    const entries: QueueEntry[] = [];
    const lib: TrackSummary[] = [];
    let start = 0;
    items.forEach((it, i) => {
      if (i === index) start = entries.length;
      if (it.track) {
        lib.push(it.track);
        entries.push(entryFromTrack(it.track));
      } else if (it.remote?.streamable) entries.push(entryFromRemote(it.remote));
    });
    const pl = usePlayer.getState();
    pl.rememberTracks(lib);
    if (shuffle !== undefined) pl.setShuffle(shuffle);
    pl.playEntries(entries, start, ctx);
  };

  const onDragEnd = (e: DragEndEvent) => {
    const { active, over } = e;
    if (!over || active.id === over.id) return;
    const from = items.findIndex((x) => x.id === active.id);
    const to = items.findIndex((x) => x.id === over.id);
    const anchor = items[to];
    setItems(arrayMove(items, from, to));
    void movePlaylistItems(p.id, [String(active.id)], { mode: from < to ? "after" : "before", item_id: anchor.id });
  };

  const removeItem = (it: PlaylistItem) => {
    setItems((xs) => xs.filter((x) => x.id !== it.id));
    void removeFromPlaylist(p.id, [it.id]);
  };

  const regenerate = async () => {
    setRegenerating(true);
    try {
      const res = await api.playlists.regenerate(p.id);
      qc.setQueryData(qk.playlist(p.id), res);
      toast.success("Fresh tracks picked");
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setRegenerating(false);
    }
  };

  const togglePinned = async () => {
    const res = await updatePlaylist(p.id, { pinned: !p.pinned });
    if (res) qc.setQueryData(qk.playlist(p.id), res);
  };

  return (
    <div>
      <div className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Mosaic covers={p.cover ? [p.cover] : p.covers} alt={p.name} seed={p.id} className="w-48 shrink-0 self-center shadow-2xl shadow-black/50 sm:w-56 sm:self-auto" />
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex items-center gap-1.5 text-xs font-semibold text-white/80 uppercase">
            {p.kind === "smart" ? <Sparkles className="size-3.5" /> : p.kind === "radio" ? <Radio className="size-3.5" /> : null}
            {p.kind === "smart" ? "Smart playlist" : p.kind === "radio" ? "Radio playlist" : "Playlist"}
          </div>
          <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
            {p.name}
          </h1>
          {p.description && (
            <p dir="auto" className="mt-2 text-sm text-white/70">
              {p.description}
            </p>
          )}
          <p className="mt-2 text-sm text-muted">
            {plural(items.length, "track")} · {formatLongDuration(p.duration_ms)} · updated {relativeTime(p.updated_at)}
          </p>
        </div>
      </div>

      <div className="mb-6 flex flex-wrap items-center gap-2">
        <Button variant="primary" size="lg" icon={<Play className="size-5 fill-current" />} disabled={!items.length} onClick={() => playFrom(0, false)}>
          Play
        </Button>
        <Button size="lg" icon={<Shuffle className="size-4" />} disabled={!items.length} onClick={() => playFrom(0, true)}>
          Shuffle
        </Button>
        {p.kind === "radio" && (
          <Button size="lg" icon={<RefreshCw className={cn("size-4", regenerating && "animate-spin")} />} disabled={offline || regenerating} onClick={() => void regenerate()}>
            Regenerate
          </Button>
        )}
        <IconButton size="lg" label="Start radio" disabled={offline} onClick={() => void startRadio([{ kind: "playlist", id: p.id }], {}, p.name)}>
          <Radio className="size-5" />
        </IconButton>
        <IconButton size="lg" label={pinned ? "Remove download" : "Download for offline"} active={pinned} onClick={() => void (pinned ? unpin("playlist", p.id) : pin("playlist", p.id))}>
          {pinned ? <CloudDownload className="size-5 text-emerald-300" /> : <Download className="size-5" />}
        </IconButton>
        <IconButton
          size="lg"
          label="More"
          onClick={(e) =>
            openMenuAt(
              e,
              [
                { label: "Play next", icon: <ListStart className="size-4" />, disabled: !items.length, onSelect: () => void playPlaylist(p.id, "next") },
                { label: "Add to queue", icon: <ListEnd className="size-4" />, disabled: !items.length, onSelect: () => void playPlaylist(p.id, "end") },
                {
                  label: "Add to another playlist…",
                  icon: <ListPlus className="size-4" />,
                  disabled: !items.length,
                  onSelect: () =>
                    useUi.getState().openAddToPlaylist({
                      tracks: items.flatMap((x) => (x.track ? [x.track] : [])),
                      remote: items.flatMap((x) => (!x.track && x.remote ? [x.remote] : [])),
                    }),
                },
                { separator: true },
                { label: "Edit details…", icon: <Pencil className="size-4" />, onSelect: () => setDialog("edit") },
                { label: p.pinned ? "Unpin from sidebar" : "Pin to sidebar", icon: p.pinned ? <PinOff className="size-4" /> : <Pin className="size-4" />, onSelect: () => void togglePinned() },
                { separator: true },
                { label: "Delete playlist…", danger: true, icon: <Trash2 className="size-4" />, onSelect: () => setDialog("delete") },
              ],
              p.name,
            )
          }
        >
          <MoreHorizontal className="size-5" />
        </IconButton>
      </div>

      {p.kind === "smart" && !offline && <SmartEditor d={d} />}

      {items.length === 0 ? (
        <Empty title="This playlist is empty" />
      ) : manual ? (
        <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
          <SortableContext items={items.map((i) => i.id)} strategy={verticalListSortingStrategy}>
            <ol>
              {items.map((it, i) => (
                <SortableRow key={it.id} it={it} index={i} onPlay={() => playFrom(i)} onRemove={() => removeItem(it)} draggable />
              ))}
            </ol>
          </SortableContext>
        </DndContext>
      ) : (
        <ol>
          {items.map((it, i) => (
            <SortableRow key={it.id} it={it} index={i} onPlay={() => playFrom(i)} />
          ))}
        </ol>
      )}

      {manual && !offline && <PlaylistSuggestions d={d} items={items} />}

      {dialog === "edit" && <EditPlaylistDialog d={d} onClose={() => setDialog(null)} />}
      <ConfirmDialog
        open={dialog === "delete"}
        onClose={() => setDialog(null)}
        title="Delete playlist?"
        message={`“${p.name}” will be deleted. The tracks stay in your library.`}
        confirmLabel="Delete"
        danger
        onConfirm={async () => {
          await deletePlaylist(p.id);
          navigate("/playlists");
        }}
      />
    </div>
  );
}

function SortableRow({
  it,
  index,
  onPlay,
  onRemove,
  draggable,
}: {
  it: PlaylistItem;
  index: number;
  onPlay: () => void;
  onRemove?: () => void;
  draggable?: boolean;
}) {
  const s = useSortable({ id: it.id, disabled: !draggable });
  const menus = useMenus();
  const { cur, playing } = useIsCurrent();
  const t = it.track;
  const r = it.remote;
  const isCurrent = !!t && cur === t.id;
  const unavailable = !t && !r?.streamable;
  const extra = onRemove ? [{ label: "Remove from playlist", icon: <X className="size-4" />, onSelect: onRemove }] : [];
  const menu = (e: React.MouseEvent) => {
    if (t) menus.track(e, [t], extra);
    else if (r) menus.remote(e, [r], undefined, {}, extra);
  };
  return (
    <li
      ref={s.setNodeRef}
      style={{ transform: CSS.Transform.toString(s.transform), transition: s.transition }}
      className={cn(
        "group flex h-[52px] items-center gap-3 rounded-md px-2 text-sm select-none hover:bg-white/6",
        s.isDragging && "relative z-10 bg-surface-3 shadow-xl",
        unavailable && "opacity-50",
      )}
      onDoubleClick={(e) => !unavailable && !fromInteractive(e) && onPlay()}
      onClick={(e) => !unavailable && isCoarsePointer() && !fromInteractive(e) && onPlay()}
      onContextMenu={menu}
    >
      {draggable && (
        <button type="button" aria-label={`Reorder ${itemTitle(it)}`} className="cursor-grab touch-none text-faint hover:text-white active:cursor-grabbing" {...s.attributes} {...s.listeners}>
          <GripVertical className="size-4" />
        </button>
      )}
      <span className="flex w-6 shrink-0 justify-center text-muted tabular-nums">
        {isCurrent ? (
          <NowPlayingEq playing={playing} />
        ) : (
          <>
            <span className="group-hover:hidden">{index + 1}</span>
            <button type="button" aria-label={`Play ${itemTitle(it)}`} onClick={onPlay} className="hidden group-hover:block hover:text-accent disabled:hidden" disabled={unavailable}>
              <Play className="size-4 fill-current" />
            </button>
          </>
        )}
      </span>
      <Cover hash={t?.cover} url={r?.artwork_url} alt="" seed={t?.album_id ?? r?.id} size={64} className="size-10 shrink-0" rounded="rounded" />
      <div className="min-w-0 flex-[2]">
        <div dir="auto" className={cn("truncate font-medium", isCurrent && "text-accent")}>
          {itemTitle(it)}
        </div>
        <div className="truncate text-xs text-muted">
          <ArtistLinks artists={t?.artists} fallback={r?.artist} />
        </div>
      </div>
      <div className="hidden min-w-0 flex-1 truncate text-xs text-muted md:block" dir="auto">
        {t ? (
          <Link to={`/albums/${t.album_id}`} className="hover:text-white hover:underline">
            {t.album_title}
          </Link>
        ) : r?.album && r.album_id ? (
          <Link to={remoteAlbumPath({ provider: r.provider, id: r.album_id })} className="hover:text-white hover:underline">
            {r.album}
          </Link>
        ) : (
          r?.album
        )}
      </div>
      <span className="hidden shrink-0 lg:block">{t ? <QualityBadge q={t.quality} compact /> : r ? <ProviderBadge provider={r.provider} /> : null}</span>
      <span className="hidden w-20 shrink-0 text-right text-xs text-faint xl:block">{relativeTime(it.added_at)}</span>
      <span className="w-12 shrink-0 text-right text-xs text-muted tabular-nums">{formatDuration(t?.duration_ms ?? r?.duration_ms)}</span>
      {onRemove && (
        <IconButton size="sm" label="Remove from playlist" onClick={onRemove} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100">
          <X className="size-4" />
        </IconButton>
      )}
      <IconButton size="sm" label="More actions" onClick={menu} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100">
        <MoreHorizontal className="size-4" />
      </IconButton>
    </li>
  );
}

const SMART_SORTS: { value: TrackSort | ""; label: string }[] = [
  { value: "", label: "Default" },
  { value: "added", label: "Date added" },
  { value: "played", label: "Most played" },
  { value: "last_played", label: "Date played" },
  { value: "rating", label: "Rating" },
  { value: "year", label: "Year" },
  { value: "artist", label: "Artist" },
  { value: "random", label: "Random" },
];

const songKey = (title: string, artist: string) => `${title}|${artist}`.toLowerCase().replace(/[^\p{L}\p{N}|]+/gu, "");

/** Songs that fit the playlist (from the library and online), each added with one click. */
function PlaylistSuggestions({ d, items }: { d: PlaylistDetail; items: PlaylistItem[] }) {
  const p = d.playlist;
  const [round, setRound] = useState(0);
  const [added, setAdded] = useState<Set<string>>(new Set());
  const songs = useMemo(
    () => items.map((it) => (it.track ? { title: it.track.title, artist: it.track.artists[0]?.name ?? it.track.artist_credit } : it.remote ? { title: it.remote.title, artist: it.remote.artist } : null)).filter((x): x is { title: string; artist: string } => !!x),
    [items],
  );
  const q = useQuery({
    queryKey: ["playlist-suggestions", p.id, round, items.length > 0],
    enabled: items.length > 0,
    staleTime: 30 * 60_000,
    queryFn: async () => {
      // A different handful of the playlist's songs each round.
      const pick = [...songs].sort(() => Math.random() - 0.5).slice(0, 5);
      const res = await api.radio.generate({
        seeds: [{ kind: "playlist", id: p.id }],
        similar_to: pick,
        size: 20,
        discovery: 0.5,
        avoid_recent_hours: 0,
        exclude_track_ids: items.flatMap((it) => (it.track ? [it.track.id] : [])),
        random_seed: Date.now(),
      });
      return res.tracks;
    },
  });
  const have = useMemo(() => new Set(songs.map((x) => songKey(x.title, x.artist))), [songs]);
  const list = (q.data ?? []).filter((t) => {
    const title = t.track?.title ?? t.remote?.title ?? "";
    const artist = t.track?.artists[0]?.name ?? t.track?.artist_credit ?? t.remote?.artist ?? "";
    return !have.has(songKey(title, artist)) && !added.has(t.track?.id ?? `${t.remote?.provider}:${t.remote?.id}`);
  });
  if (items.length === 0) return null;
  const add = async (t: RadioTrack) => {
    const key = t.track?.id ?? `${t.remote?.provider}:${t.remote?.id}`;
    setAdded((cur) => new Set(cur).add(key));
    try {
      await addToPlaylist(p.id, t.track ? [t.track] : [], t.remote ? [t.remote] : []);
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  return (
    <Section
      title="Suggested songs"
      className="mt-10"
      action={
        <IconButton label="Other suggestions" onClick={() => setRound((r) => r + 1)} disabled={q.isFetching}>
          <RefreshCw className={cn("size-4", q.isFetching && "animate-spin")} />
        </IconButton>
      }
    >
      {q.isPending ? (
        <Loading />
      ) : list.length === 0 ? (
        <p className="text-sm text-muted">No suggestions right now.</p>
      ) : (
        <ul>
          {list.slice(0, 10).map((t) => {
            const lib = t.track;
            const rem = t.remote;
            const title = lib?.title ?? rem?.title ?? "";
            const play = () => (lib ? usePlayer.getState().playTracks([lib], 0, null) : rem && usePlayer.getState().playRemote([rem], 0, null));
            return (
              <li key={lib?.id ?? `${rem?.provider}:${rem?.id}`} className="group flex items-center gap-3 rounded-md px-2 py-1.5 hover:bg-white/5" onDoubleClick={play}>
                <div className="relative shrink-0">
                  <Cover hash={lib?.cover} url={rem?.artwork_url} alt={title} size={64} className="size-10" rounded="rounded" />
                  <button
                    type="button"
                    aria-label={`Play ${title}`}
                    onClick={play}
                    className="absolute inset-0 flex items-center justify-center rounded bg-black/55 opacity-0 transition group-hover:opacity-100 focus-visible:opacity-100"
                  >
                    <Play className="size-4 fill-white" />
                  </button>
                </div>
                <span className="min-w-0 flex-1">
                  <span dir="auto" className="block truncate text-sm">
                    {title}
                  </span>
                  <span className="block truncate text-xs text-muted">
                    {lib ? <ArtistLinks artists={lib.artists} fallback={lib.artist_credit} /> : rem?.artist}
                    {rem && <ProviderBadge provider={rem.provider} className="ml-2" />}
                  </span>
                </span>
                <span className="hidden text-xs text-muted tabular-nums sm:block">{formatDuration(lib?.duration_ms ?? rem?.duration_ms ?? null)}</span>
                <Button size="sm" variant="ghost" icon={<Plus className="size-4" />} onClick={() => void add(t)}>
                  Add
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </Section>
  );
}

function SmartEditor({ d }: { d: PlaylistDetail }) {
  const qc = useQueryClient();
  const [query, setQuery] = useState(d.smart_query ?? "");
  const [sort, setSort] = useState(d.smart_sort ?? "");
  const [limit, setLimit] = useState(String(d.smart_limit ?? 100));
  const [busy, setBusy] = useState(false);
  const dirty = query !== (d.smart_query ?? "") || sort !== (d.smart_sort ?? "") || limit !== String(d.smart_limit ?? 100);
  return (
    <div className="mb-6 rounded-xl border border-line bg-surface p-4">
      <div className="mb-2 flex items-center gap-2 text-sm font-semibold">
        <Sparkles className="size-4 text-accent" /> Rules
      </div>
      <div className="flex flex-wrap items-end gap-3">
        <div className="min-w-64 flex-1">
          <FilterBox value={query} onChange={setQuery} placeholder="genre:jazz year:1955..1965 rating:>=7" />
        </div>
        <Field label="Sort" className="w-44">
          <Select value={sort} onChange={(e) => setSort(e.target.value)}>
            {SMART_SORTS.map((s) => (
              <option key={s.value} value={s.value}>
                {s.label}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Limit" className="w-24">
          <TextInput inputMode="numeric" value={limit} onChange={(e) => setLimit(e.target.value)} />
        </Field>
        <Button
          variant="primary"
          disabled={!dirty}
          loading={busy}
          onClick={async () => {
            setBusy(true);
            try {
              const res = await api.playlists.update(d.playlist.id, { smart_query: query, smart_sort: sort, smart_limit: Number(limit) || 100 });
              qc.setQueryData(qk.playlist(d.playlist.id), res);
              toast.success("Rules saved");
            } catch (e) {
              toast.error(errorMessage(e));
            } finally {
              setBusy(false);
            }
          }}
        >
          Save rules
        </Button>
      </div>
    </div>
  );
}

function EditPlaylistDialog({ d, onClose }: { d: PlaylistDetail; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(d.playlist.name);
  const [description, setDescription] = useState(d.playlist.description ?? "");
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title="Edit playlist"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!name.trim()}
            onClick={async () => {
              setBusy(true);
              try {
                const res = await updatePlaylist(d.playlist.id, { name: name.trim(), description });
                if (res) qc.setQueryData(qk.playlist(d.playlist.id), res);
                onClose();
              } finally {
                setBusy(false);
              }
            }}
          >
            Save
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="Name">
          <TextInput value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Description">
          <TextArea rows={3} value={description} onChange={(e) => setDescription(e.target.value)} />
        </Field>
      </div>
    </Dialog>
  );
}
