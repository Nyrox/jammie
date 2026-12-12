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
import { GripVertical, History, ListPlus, Sparkles, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import type { QueueEntry, TrackSummary } from "@/api/types";
import { formatDuration, formatLongDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { createPlaylist } from "@/offline/actions";
import { entryInfo, usePlayer } from "@/stores/player";
import { useRadio } from "@/stores/radio";
import { useUi } from "@/stores/ui";
import { Cover } from "@/components/ui/Misc";
import { Button, IconButton } from "@/components/ui/Button";
import { NowPlayingEq } from "@/components/library/TrackList";
import { ReasonList } from "@/components/library/Reasons";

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
  if (!info) return null;
  return (
    <li
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("group rounded-md", isDragging && "relative z-10 bg-surface-3 shadow-xl", current && "bg-white/6")}
    >
      <div className="flex items-center gap-2 px-1.5 py-1.5">
        <button
          type="button"
          aria-label="Reorder"
          className="cursor-grab touch-none text-white/30 hover:text-white active:cursor-grabbing"
          {...attributes}
          {...listeners}
        >
          <GripVertical className="size-4" />
        </button>
        <button
          type="button"
          className="flex min-w-0 flex-1 items-center gap-2.5 text-left"
          onDoubleClick={() => usePlayer.getState().jump(index)}
          onClick={(e) => e.detail === 0 && usePlayer.getState().jump(index)}
          title="Double-click to play"
        >
          <Cover hash={info.cover} url={info.coverUrl} alt={info.album ?? info.title} size={64} className="size-9 shrink-0" rounded="rounded" />
          <span className="min-w-0 flex-1">
            <span dir="auto" className={cn("block truncate text-sm", current && "text-accent")}>
              {info.title}
            </span>
            <span dir="auto" className="block truncate text-xs text-muted">
              {info.artist}
              {entry.remote && <span className="text-fuchsia-300"> · {entry.remote.provider}</span>}
            </span>
          </span>
        </button>
        {current ? (
          <NowPlayingEq playing={!!playing} />
        ) : (
          <span className="text-xs text-muted tabular-nums group-hover:hidden">{formatDuration(info.durationMs)}</span>
        )}
        {reason && (
          <IconButton size="sm" label="Why this track?" active={why} onClick={() => setWhy(!why)}>
            <Sparkles className="size-3.5" />
          </IconButton>
        )}
        {onRemove && (
          <IconButton size="sm" label="Remove from queue" onClick={onRemove} className="hidden group-hover:inline-flex">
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

export function QueuePanel() {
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

  const saveAsPlaylist = async () => {
    const ids = queue.items.map((e) => e.track_id).filter((x): x is string => !!x);
    if (ids.length === 0) return;
    const name = window.prompt("Playlist name", `Queue ${new Date().toLocaleDateString()}`);
    if (!name) return;
    await createPlaylist({ name, track_ids: ids });
    toast.success(`Saved ${ids.length} tracks as “${name}”`);
  };

  return (
    <aside aria-label="Queue" className="flex h-full w-full flex-col border-l border-line bg-surface lg:w-[340px]">
      <div className="flex items-center gap-2 border-b border-line px-4 py-3">
        <h2 className="flex-1 font-semibold">Queue</h2>
        <IconButton size="sm" label="History" active={showHistory} onClick={() => setShowHistory(!showHistory)}>
          <History className="size-4" />
        </IconButton>
        <IconButton size="sm" label="Save queue as playlist" onClick={() => void saveAsPlaylist()}>
          <ListPlus className="size-4" />
        </IconButton>
        <IconButton size="sm" label="Close queue" onClick={close}>
          <X className="size-4" />
        </IconButton>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-2 py-3">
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
                      onClick={() => usePlayer.getState().clearUpcoming()}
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
