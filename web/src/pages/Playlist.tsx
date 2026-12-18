import { useShowMore } from "@/components/ui/ShowMore";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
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
import { CloudDownload, Download, ListEnd, ListPlus, ListStart, MoreHorizontal, Pencil, Pin, PinOff, Play, Plus, Radio, RefreshCw, Sparkles, Trash2, WifiOff, X } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { PlaylistDetail, PlaylistItem, QueueEntry, RadioTrack, TrackSort, TrackSummary } from "@/api/types";
import { formatDuration, formatLongDuration, plural, relativeTime } from "@/lib/format";
import { playPlaylist, startRadio, type EnqueueMode } from "@/lib/playback";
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
import { FilterBox, PlayCircle, ShuffleButton } from "@/components/library/ListControls";
import { ProviderBadge, ProviderBadges, QualityBadge } from "@/components/library/Badges";
import { useMenus } from "@/components/menus/menus";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { RemoteAlbumLink, RemoteArtistLinks } from "@/components/remote/RemoteItems";
import { RowLove, SongTitleLink } from "@/components/library/SongTitle";
import { useRowSelection } from "@/components/library/useRowSelection";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
import { useUi, type MenuItem } from "@/stores/ui";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog, Dialog } from "@/components/ui/Dialog";
import { Field, Select, TextArea, TextInput } from "@/components/ui/Inputs";
import { Cover, Empty, ErrorState, Loading, Section } from "@/components/ui/Misc";
const toast = toastFor("library");

export function PlaylistPage() {
  const { id = "" } = useParams();
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.playlist(id), queryFn: () => api.playlists.get(id), enabled: !offline });
  const off = useLiveQuery(() => offlinePlaylist(id), [id], offline);
  const data = offline ? off : q.data;
  if (!offline && q.isPending) return <Loading />;
  if (!offline && q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  if (offline && off === undefined) return <Loading />;
  if (!data) return <Empty icon={<WifiOff className="size-10" />} title="Playlist not available offline" />;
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
  const menus = useMenus();
  const listRef = useRef<HTMLOListElement>(null);

  // "Edit details…" from a playlist's menu elsewhere lands here with `?edit=1`.
  const [params, setParams] = useSearchParams();
  useEffect(() => {
    if (params.get("edit") !== "1") return;
    setDialog("edit");
    setParams(
      (cur) => {
        const n = new URLSearchParams(cur);
        n.delete("edit");
        return n;
      },
      { replace: true },
    );
  }, [params, setParams]);

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: isCoarsePointer() ? { delay: 250, tolerance: 6 } : { distance: 5 } }),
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

  const removeItems = (xs: PlaylistItem[]) => {
    const ids = new Set(xs.map((x) => x.id));
    setItems((cur) => cur.filter((x) => !ids.has(x.id)));
    void removeFromPlaylist(p.id, [...ids]);
  };

  const sel = useRowSelection(items, (it) => it.id, {
    play: (i) => !unavailable(items[i]) && playFrom(i),
    reveal: (i) => listRef.current?.querySelector(`[data-row="${i}"]`)?.scrollIntoView({ block: "nearest" }),
  });

  /** Play or queue some of the playlist's items (library songs and online ones). */
  const playItems = (xs: PlaylistItem[], mode: EnqueueMode) => {
    const lib = xs.flatMap((x) => (x.track ? [x.track] : []));
    const entries = xs.flatMap((x) => (x.track ? [entryFromTrack(x.track)] : x.remote?.streamable ? [entryFromRemote(x.remote)] : []));
    if (!entries.length) return;
    const pl = usePlayer.getState();
    pl.rememberTracks(lib);
    if (mode === "now") pl.playEntries(entries, 0, ctx);
    else {
      pl.enqueueEntries(entries, mode);
      toast.success(mode === "next" ? `Playing next: ${plural(entries.length, "song")}` : `Added to queue: ${plural(entries.length, "song")}`);
    }
  };

  const openMenu = (e: React.MouseEvent, targets: PlaylistItem[]) => {
    const n = targets.length;
    const remove: MenuItem[] = manual
      ? [{ label: n === 1 ? "Remove from playlist" : `Remove ${n} songs from playlist`, icon: <X className="size-4" />, onSelect: () => removeItems(targets) }]
      : [];
    const lib = targets.flatMap((x) => (x.track ? [x.track] : []));
    if (n === 1 && targets[0].remote && !targets[0].track) return menus.remote(e, [targets[0].remote], undefined, {}, remove);
    if (lib.length === n) return menus.track(e, lib, remove);
    // Library and online songs together: what applies to both.
    const remote = targets.flatMap((x) => (!x.track && x.remote ? [x.remote] : []));
    menus.open(
      e,
      [
        { label: "Play", icon: <Play className="size-4" />, onSelect: () => playItems(targets, "now") },
        { label: "Play next", icon: <ListStart className="size-4" />, onSelect: () => playItems(targets, "next") },
        { label: "Add to queue", icon: <ListEnd className="size-4" />, onSelect: () => playItems(targets, "end") },
        { label: "Add to playlist…", icon: <ListPlus className="size-4" />, onSelect: () => useUi.getState().openAddToPlaylist({ tracks: lib, remote }) },
        ...(remove.length ? [{ separator: true }, ...remove] : []),
      ],
      `${n} songs`,
    );
  };

  const onRowMenu = (e: React.MouseEvent, i: number) => openMenu(e, sel.menuTargets(i));

  // Menu key / Shift+F10 on the focused list: the menu for the selection.
  const onListMenu = (e: React.MouseEvent) => {
    if (e.target !== e.currentTarget || sel.selected.size === 0) return;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-row="${sel.anchor.current ?? 0}"]`);
    const r = el?.getBoundingClientRect();
    e.preventDefault();
    openMenu(
      { clientX: r ? r.left + 48 : e.clientX, clientY: r ? r.bottom : e.clientY, type: "contextmenu", preventDefault() {}, stopPropagation() {} } as unknown as React.MouseEvent,
      sel.selectedItems(),
    );
  };

  const regenerate = async () => {
    setRegenerating(true);
    try {
      const res = await api.playlists.regenerate(p.id);
      qc.setQueryData(qk.playlist(p.id), res);
      toast.success("Fresh songs picked");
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

  const list = (draggable: boolean) => (
    <ol
      ref={listRef}
      role="grid"
      aria-rowcount={items.length}
      aria-multiselectable
      tabIndex={0}
      onKeyDown={sel.onKeyDown}
      onContextMenu={onListMenu}
      className="rounded-md outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
    >
      {items.map((it, i) => (
        <SortableRow
          key={it.id}
          it={it}
          index={i}
          digits={String(items.length).length}
          selected={sel.selected.has(it.id)}
          onClick={(e) => sel.onRowClick(e, i)}
          onPlay={() => playFrom(i)}
          onMenu={(e) => onRowMenu(e, i)}
          onRemove={manual ? () => removeItems([it]) : undefined}
          draggable={draggable}
        />
      ))}
    </ol>
  );

  return (
    <div>
      <div className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Mosaic covers={p.cover ? [p.cover] : p.covers} alt={p.name} seed={p.id} className="w-48 shrink-0 self-center shadow-2xl shadow-black/50 sm:w-56 sm:self-auto" />
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex items-center gap-1.5 text-xs font-semibold tracking-wide text-white/80 uppercase">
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
            {plural(items.length, "song")} · {formatLongDuration(p.duration_ms)} · updated {relativeTime(p.updated_at)}
          </p>
        </div>
      </div>

      <div className="mb-6 flex flex-wrap items-center gap-2">
        <PlayCircle disabled={!items.length} onClick={() => playFrom(0, false)} />
        <ShuffleButton disabled={!items.length} onClick={() => playFrom(0, true)} />
        {p.kind === "radio" && (
          <IconButton size="lg" label="Regenerate" disabled={offline || regenerating} onClick={() => void regenerate()}>
            <RefreshCw className={cn("size-5", regenerating && "animate-spin")} />
          </IconButton>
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
                  label: "Add to playlist…",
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
        <Empty compact title="This playlist is empty" />
      ) : manual ? (
        <DndContext sensors={sensors} collisionDetection={closestCenter} onDragStart={swallowClicks} onDragEnd={(e) => (allowClicks(), onDragEnd(e))} onDragCancel={allowClicks}>
          <SortableContext items={items.map((i) => i.id)} strategy={verticalListSortingStrategy}>
            {list(true)}
          </SortableContext>
        </DndContext>
      ) : (
        list(false)
      )}

      {manual && !offline && <PlaylistSuggestions d={d} items={items} />}

      {dialog === "edit" && <EditPlaylistDialog d={d} onClose={() => setDialog(null)} />}
      <ConfirmDialog
        open={dialog === "delete"}
        onClose={() => setDialog(null)}
        title="Delete playlist?"
        message={`“${p.name}” will be deleted. Its songs stay in your library.`}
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

const unavailable = (it: PlaylistItem | undefined) => !it?.track && !it?.remote?.streamable;

/**
 * Releasing a dragged row is no click: the browser would deliver one to whatever link is under the
 * pointer then (the rows have just moved, so the app no longer handles it and the page reloads).
 * From drag start until just after the drop, swallow the next click.
 */
const stopClick = (e: MouseEvent) => {
  e.preventDefault();
  e.stopPropagation();
};
function swallowClicks() {
  window.addEventListener("click", stopClick, { capture: true, once: true });
}
function allowClicks() {
  setTimeout(() => window.removeEventListener("click", stopClick, { capture: true }), 300);
}

function SortableRow({
  it,
  index,
  digits,
  selected,
  onClick,
  onPlay,
  onMenu,
  onRemove,
  draggable,
}: {
  it: PlaylistItem;
  index: number;
  digits: number;
  selected: boolean;
  onClick: (e: React.MouseEvent) => void;
  onPlay: () => void;
  onMenu: (e: React.MouseEvent) => void;
  onRemove?: () => void;
  draggable?: boolean;
}) {
  const s = useSortable({ id: it.id, disabled: !draggable });
  const { cur, playing } = useIsCurrent();
  const t = it.track;
  const r = it.remote;
  const isCurrent = !!t && cur === t.id;
  const off = unavailable(it);
  const downloaded = useDownloads((st) => !!t && st.downloaded.has(t.id));
  return (
    <li
      ref={s.setNodeRef}
      role="row"
      aria-selected={selected}
      data-row={index}
      style={{ transform: CSS.Transform.toString(s.transform), transition: s.transition }}
      className={cn(
        // Same row as the library's (TrackList's TrackRow).
        "group flex h-[60px] cursor-default items-center gap-3 rounded-md px-1 text-[15px] select-none sm:pl-0 active:bg-white/8 sm:h-[52px] sm:text-sm",
        selected ? "bg-white/12" : "hover:bg-white/6",
        s.isDragging && "relative z-10 bg-surface-3 shadow-xl",
        off && "opacity-50",
      )}
      {...(draggable ? { ...s.attributes, ...s.listeners, role: "row", "aria-roledescription": "Reorderable song" } : {})}
      onClick={onClick}
      onDoubleClick={(e) => !off && !fromInteractive(e) && onPlay()}
      onContextMenu={(e) => {
        e.stopPropagation();
        onMenu(e);
      }}
    >
      <span style={{ width: `max(1rem, ${digits}ch)` }} className="hidden shrink-0 items-center justify-end text-muted tabular-nums sm:flex">
        {isCurrent ? (
          <NowPlayingEq playing={playing} />
        ) : (
          <>
            <span className={cn(!off && "group-hover:hidden")}>{index + 1}</span>
            <button type="button" aria-label={`Play ${itemTitle(it)}`} onClick={onPlay} className="hidden group-hover:block hover:text-accent disabled:hidden" disabled={off}>
              <Play className="size-4 fill-current" />
            </button>
          </>
        )}
      </span>
      <Cover hash={t?.cover} url={r?.artwork_url} alt="" seed={t?.album_id ?? r?.id} size={128} className="size-11 shrink-0 sm:size-9" rounded="rounded" />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          {t ? (
            <SongTitleLink id={t.id} title={t.title} className={cn("font-medium", isCurrent && "text-accent")} />
          ) : (
            <span dir="auto" className="truncate font-medium">
              {itemTitle(it)}
            </span>
          )}
          <span className="hidden items-center gap-2 sm:flex">
            {t ? (
              <>
                <QualityBadge q={t.quality} compact />
                <ProviderBadges providers={t.providers} max={2} />
              </>
            ) : r ? (
              <ProviderBadge provider={r.provider} />
            ) : null}
          </span>
          {downloaded && <CloudDownload className="size-3.5 shrink-0 text-emerald-400" aria-label="Downloaded" />}
        </div>
        <div className="truncate text-[13px] text-muted sm:text-xs">{t ? <ArtistLinks artists={t.artists} fallback={t.artist_credit} /> : r ? <RemoteArtistLinks t={r} /> : null}</div>
      </div>
      <div className="hidden w-[28%] min-w-0 truncate text-muted md:block" dir="auto">
        {t ? (
          <Link to={`/albums/${t.album_id}`} className="hover:text-white hover:underline">
            {t.album_title}
          </Link>
        ) : r ? (
          <RemoteAlbumLink t={r} />
        ) : null}
      </div>
      <span className="hidden w-20 shrink-0 text-right text-xs text-faint xl:block">{relativeTime(it.added_at)}</span>
      <span className="hidden sm:contents">{t ? <RowLove t={t} selected={selected} /> : <span className="w-5 shrink-0" />}</span>
      <span className="hidden w-12 shrink-0 text-right text-xs text-muted tabular-nums sm:block">{formatDuration(t?.duration_ms ?? r?.duration_ms)}</span>
      {onRemove && (
        <IconButton size="sm" label="Remove from playlist" onClick={onRemove} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 max-sm:hidden">
          <X className="size-4" />
        </IconButton>
      )}
      <IconButton
        size="sm"
        label="More actions"
        onClick={onMenu}
        className={cn("opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100", selected && "opacity-100")}
      >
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
  const more = useShowMore(list.length, 10);
  const menus = useMenus();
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
        <Loading compact />
      ) : list.length === 0 ? (
        <Empty compact title="No suggestions right now" />
      ) : (
        <ul>
          {list.slice(0, more.limit).map((t) => {
            const lib = t.track;
            const rem = t.remote;
            const title = lib?.title ?? rem?.title ?? "";
            const play = () => (lib ? usePlayer.getState().playTracks([lib], 0, null) : rem && usePlayer.getState().playRemote([rem], 0, null));
            const onMenu = (e: React.MouseEvent) => (lib ? menus.track(e, [lib]) : rem ? menus.remote(e, [rem]) : undefined);
            return (
              // Laid out like the playlist's own rows; "Add" sits where they have the heart.
              <li
                key={lib?.id ?? `${rem?.provider}:${rem?.id}`}
                className="group flex h-[60px] items-center gap-3 rounded-md px-1 text-[15px] select-none hover:bg-white/6 active:bg-white/8 sm:h-[52px] sm:pl-0 sm:text-sm"
                onDoubleClick={(e) => !fromInteractive(e) && play()}
                onClick={(e) => isCoarsePointer() && !fromInteractive(e) && play()}
                onContextMenu={onMenu}
              >
                <div className="relative shrink-0">
                  <Cover hash={lib?.cover} url={rem?.artwork_url} alt={title} size={128} className="size-11 sm:size-9" rounded="rounded" />
                  <button
                    type="button"
                    aria-label={`Play ${title}`}
                    onClick={play}
                    className="absolute inset-0 hidden items-center justify-center rounded bg-black/50 opacity-0 group-hover:opacity-100 sm:flex"
                  >
                    <Play className="size-4 fill-white" />
                  </button>
                </div>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    {lib ? (
                      <SongTitleLink id={lib.id} title={title} className="font-medium" />
                    ) : (
                      <span dir="auto" className="truncate font-medium">
                        {title}
                      </span>
                    )}
                    <span className="hidden items-center gap-2 sm:flex">
                      {lib ? (
                        <>
                          <QualityBadge q={lib.quality} compact />
                          <ProviderBadges providers={lib.providers} max={2} />
                        </>
                      ) : rem ? (
                        <ProviderBadge provider={rem.provider} />
                      ) : null}
                    </span>
                  </div>
                  <div className="truncate text-[13px] text-muted sm:text-xs">
                    {lib ? <ArtistLinks artists={lib.artists} fallback={lib.artist_credit} /> : rem ? <RemoteArtistLinks t={rem} /> : null}
                  </div>
                </div>
                <div className="hidden w-[28%] min-w-0 truncate text-muted md:block">
                  {lib ? (
                    <Link to={`/albums/${lib.album_id}`} dir="auto" className="hover:text-white hover:underline">
                      {lib.album_title}
                    </Link>
                  ) : rem ? (
                    <RemoteAlbumLink t={rem} />
                  ) : null}
                </div>
                <IconButton size="sm" label="Add to this playlist" onClick={() => void add(t)}>
                  <Plus className="size-4" />
                </IconButton>
                <span className="hidden w-12 shrink-0 text-right text-xs text-muted tabular-nums sm:block">{formatDuration(lib?.duration_ms ?? rem?.duration_ms ?? null)}</span>
                <IconButton size="sm" label="More actions" onClick={onMenu} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100">
                  <MoreHorizontal className="size-4" />
                </IconButton>
              </li>
            );
          })}
        </ul>
      )}
      {more.control}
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
