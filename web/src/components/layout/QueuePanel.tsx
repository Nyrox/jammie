import { useMemo, useState } from "react";
import {
  DndContext,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import { SortableContext, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { GripVertical, History, ListPlus, Play, Sparkles, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import type { QueueEntry, TrackSummary } from "@/api/types";
import { formatDuration, formatLongDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { entryInfo, usePlayer } from "@/stores/player";
import { useRadio } from "@/stores/radio";
import { useUi, type MenuItem } from "@/stores/ui";
import { Cover } from "@/components/ui/Misc";
import { Button, IconButton } from "@/components/ui/Button";
import { NowPlayingEq } from "@/components/library/TrackList";
import { ReasonList } from "@/components/library/Reasons";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { useMenus } from "@/components/menus/menus";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";

function QueueRow({
  entry,
  index,
  tracks,
  current,
  playing,
  onRemove,
}: {
  entry: QueueEntry;
  index: number;
  tracks: Record<string, TrackSummary>;
  current?: boolean;
  playing?: boolean;
  onRemove?: () => void;
}) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: entry.uid });
  const info = entryInfo(entry, tracks);
  const key = entry.track_id ?? (entry.remote ? `${entry.remote.provider}:${entry.remote.id}` : "");
  const reason = useRadio((s) => s.reasons[key]);
  const [why, setWhy] = useState(false);
  const menus = useMenus();
  if (!info) return null;
  const track = entry.track_id ? tracks[entry.track_id] : undefined;
  const jump = () => usePlayer.getState().jump(index);
  const onMenu = (e: React.MouseEvent) => {
    const own: MenuItem[] = [
      ...(current ? [] : [{ label: "Play from here", icon: <Play className="size-4" />, onSelect: jump }]),
      ...(onRemove ? [{ label: "Remove from queue", icon: <X className="size-4" />, onSelect: onRemove }] : []),
      { separator: true },
    ];
    if (track) menus.open(e, [...own, ...menus.trackItems([track], [], { playback: false })], track.title);
    else if (entry.remote) menus.open(e, [...own, ...menus.remoteItems([entry.remote], undefined, { playback: false })], entry.remote.title);
  };
  return (
    <li
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("group rounded-md hover:bg-white/5", isDragging && "relative z-10 bg-surface-3 shadow-xl", current && "bg-white/6")}
      onContextMenu={onMenu}
    >
      <div
        className="flex items-center gap-2 px-1.5 py-1.5 select-none"
        onDoubleClick={(e) => !current && !fromInteractive(e) && jump()}
        onClick={(e) => !current && isCoarsePointer() && !fromInteractive(e) && jump()}
      >
        <button
          type="button"
          aria-label={`Reorder ${info.title}`}
          className="cursor-grab touch-none text-white/30 hover:text-white active:cursor-grabbing"
          {...attributes}
          {...listeners}
        >
          <GripVertical className="size-4" />
        </button>
        <div className="relative shrink-0">
          <Cover hash={info.cover} url={info.coverUrl} alt={info.album ?? info.title} size={64} className="size-9" rounded="rounded" />
          {!current && (
            <button
              type="button"
              aria-label={`Play ${info.title}`}
              title="Play from here"
              onClick={jump}
              className="absolute inset-0 flex items-center justify-center rounded bg-black/55 opacity-0 transition group-hover:opacity-100 focus-visible:opacity-100"
            >
              <Play className="size-4 fill-white" />
            </button>
          )}
        </div>
        <span className="min-w-0 flex-1">
          <span dir="auto" className={cn("block truncate text-sm", current && "text-accent")}>
            {info.title}
          </span>
          <span className="block truncate text-xs text-muted">
            <ArtistLinks artists={track?.artists} fallback={info.artist} />
            {entry.remote && <span className="text-fuchsia-300"> · {entry.remote.provider}</span>}
          </span>
        </span>
        {current ? (
          <NowPlayingEq playing={!!playing} />
        ) : (
          <span
            className={cn(
              "text-xs text-muted tabular-nums",
              onRemove && "group-focus-within:hidden group-hover:hidden [@media(pointer:coarse)]:hidden",
            )}
          >
            {formatDuration(info.durationMs)}
          </span>
        )}
        {reason && (
          <IconButton size="sm" label="Why this track?" active={why} aria-expanded={why} onClick={() => setWhy(!why)}>
            <Sparkles className="size-3.5" />
          </IconButton>
        )}
        {onRemove && (
          <IconButton
            size="sm"
            label="Remove from queue"
            onClick={onRemove}
            className="hidden group-focus-within:inline-flex group-hover:inline-flex [@media(pointer:coarse)]:inline-flex"
          >
            <X className="size-3.5" />
          </IconButton>
        )}
      </div>
      {why && reason && (
        <div className="mx-2 mb-2 rounded-lg bg-black/30 p-2">
          <ReasonList reasons={reason.reasons} compact />
        </div>
      )}
    </li>
  );
}

/** The play queue: the sidebar panel, or (`embedded`) the Queue tab of the full-screen player. */
export function QueuePanel({ embedded = false }: { embedded?: boolean } = {}) {
  const queue = usePlayer((s) => s.queue);
  const tracks = usePlayer((s) => s.tracks);
  const playing = usePlayer((s) => s.playing);
  const close = () => useUi.getState().setQueueOpen(false);
  const [showHistory, setShowHistory] = useState(false);
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const cur = queue.index;
  const history = queue.items.slice(0, Math.max(0, cur));
  const upcoming = queue.items.slice(cur + 1);
  const priority = upcoming.filter((e) => e.priority);
  const rest = upcoming.filter((e) => !e.priority);
  const remainingMs = useMemo(
    () =>
      upcoming.reduce((s, e) => s + ((e.track_id ? tracks[e.track_id]?.duration_ms : e.remote?.duration_ms) ?? 0), 0),
    [upcoming, tracks],
  );

  const onDragEnd = (e: DragEndEvent) => {
    if (!e.over || e.active.id === e.over.id) return;
    const from = queue.items.findIndex((x) => x.uid === e.active.id);
    const to = queue.items.findIndex((x) => x.uid === e.over!.id);
    if (from >= 0 && to >= 0) usePlayer.getState().move(from, to);
  };

  // Same dialog as "Add to playlist…": pick an existing playlist or create a new one.
  const saveAsPlaylist = () => {
    const lib = queue.items.map((e) => (e.track_id ? tracks[e.track_id] : undefined)).filter((t): t is TrackSummary => !!t);
    const remote = queue.items.map((e) => e.remote).filter((r): r is NonNullable<typeof r> => !!r);
    if (lib.length + remote.length === 0) return;
    useUi.getState().openAddToPlaylist({ tracks: lib, remote });
  };

  const clearUpcoming = () => {
    const before = usePlayer.getState().queue;
    const n = upcoming.length;
    usePlayer.getState().clearUpcoming();
    toast(`Cleared ${n === 1 ? "1 track" : `${n} tracks`} from the queue`, {
      action: {
        label: "Undo",
        onClick: () => {
          const now = usePlayer.getState().queue;
          // Only restore if the user hasn't moved on to something else meanwhile.
          if (now.items[now.index]?.uid === before.items[before.index]?.uid) usePlayer.setState({ queue: before });
        },
      },
    });
  };

  return (
    <aside aria-label="Queue" className={cn("flex h-full w-full flex-col", !embedded && "border-l border-line bg-surface lg:w-[340px]")}>
      <div className={cn("flex items-center gap-2", embedded ? "pb-2" : "border-b border-line px-4 py-3")}>
        {/* Embedded, the tab already says "Queue". */}
        {embedded ? <span className="flex-1" /> : <h2 className="flex-1 font-semibold">Queue</h2>}
        <IconButton size="sm" label={showHistory ? "Hide previously played" : "Show previously played"} aria-pressed={showHistory} active={showHistory} onClick={() => setShowHistory(!showHistory)}>
          <History className="size-4" />
        </IconButton>
        <IconButton size="sm" label="Save queue as playlist" disabled={queue.items.length === 0} onClick={saveAsPlaylist}>
          <ListPlus className="size-4" />
        </IconButton>
        {!embedded && (
          <IconButton size="sm" label="Close queue" onClick={close}>
            <X className="size-4" />
          </IconButton>
        )}
      </div>
      <div className={cn("min-h-0 flex-1 overflow-y-auto", embedded ? "-mx-2" : "px-2 py-3")}>
        {queue.items.length === 0 ? (
          <p className="px-2 py-12 text-center text-sm text-muted">The queue is empty. Play something!</p>
        ) : (
          <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
            <SortableContext items={queue.items.map((e) => e.uid)} strategy={verticalListSortingStrategy}>
              {showHistory && history.length > 0 && (
                <>
                  <h3 className="px-2 pb-1 text-xs font-semibold tracking-wide text-muted uppercase">Previously played</h3>
                  <ul className="mb-3 opacity-70">
                    {history.map((e, i) => (
                      <QueueRow key={e.uid} entry={e} index={i} tracks={tracks} />
                    ))}
                  </ul>
                </>
              )}
              {cur >= 0 && queue.items[cur] && (
                <>
                  <h3 className="px-2 pb-1 text-xs font-semibold tracking-wide text-muted uppercase">Now playing</h3>
                  <ul className="mb-3">
                    <QueueRow entry={queue.items[cur]} index={cur} tracks={tracks} current playing={playing} />
                  </ul>
                </>
              )}
              {priority.length > 0 && (
                <>
                  <h3 className="px-2 pb-1 text-xs font-semibold tracking-wide text-muted uppercase">Next in queue</h3>
                  <ul className="mb-3">
                    {priority.map((e) => {
                      const idx = queue.items.indexOf(e);
                      return (
                        <QueueRow key={e.uid} entry={e} index={idx} tracks={tracks} onRemove={() => usePlayer.getState().removeAt(idx)} />
                      );
                    })}
                  </ul>
                </>
              )}
              {rest.length > 0 && (
                <>
                  <div className="flex items-center px-2 pb-1">
                    <h3 className="flex-1 text-xs font-semibold tracking-wide text-muted uppercase">
                      Up next · {rest.length} · {formatLongDuration(remainingMs)}
                    </h3>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon={<Trash2 className="size-3.5" />}
                      onClick={clearUpcoming}
                    >
                      Clear
                    </Button>
                  </div>
                  <ul>
                    {rest.map((e) => {
                      const idx = queue.items.indexOf(e);
                      return (
                        <QueueRow key={e.uid} entry={e} index={idx} tracks={tracks} onRemove={() => usePlayer.getState().removeAt(idx)} />
                      );
                    })}
                  </ul>
                </>
              )}
            </SortableContext>
          </DndContext>
        )}
      </div>
    </aside>
  );
}
