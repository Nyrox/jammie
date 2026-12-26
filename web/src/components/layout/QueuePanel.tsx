import { ProviderBadge } from "@/components/library/Badges";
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
import { CircleCheck, Cloud, History, ListMusic, Play, Sparkles, Trash2, X } from "lucide-react";
import { toastFor } from "@/lib/notify";
import type { QueueEntry, TrackSummary } from "@/api/types";
import { formatDuration, formatLongDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { entryInfo, usePlayer } from "@/stores/player";
import { useRadio } from "@/stores/radio";
import { remoteKey, useMatches } from "@/stores/matches";
import { api } from "@/api/endpoints";
import { providerLabel } from "@/lib/format";
import { useUi, type MenuItem } from "@/stores/ui";
import { Cover, Empty } from "@/components/ui/Misc";
import { IconButton } from "@/components/ui/Button";
import { NowPlayingEq } from "@/components/library/TrackList";
import { ReasonList } from "@/components/library/Reasons";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { SongTitleLink } from "@/components/library/SongTitle";
import { RemoteArtistLinks } from "@/components/remote/RemoteItems";
import { useMenus } from "@/components/menus/menus";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
const toast = toastFor("playback");

const sourceUrls = new Map<string, Promise<string | null>>();

/** Where a library song comes from online (its preferred source's page, else its best one's). */
function librarySourceUrl(trackId: string): Promise<string | null> {
  let p = sourceUrls.get(trackId);
  if (!p) {
    p = api.tracks
      .get(trackId)
      .then((d) => {
        const linked = d.sources.filter((s) => s.external_url);
        linked.sort((a, b) => Number(b.preferred) - Number(a.preferred) || b.quality_score - a.quality_score);
        return linked[0]?.external_url ?? null;
      })
      .catch(() => {
        sourceUrls.delete(trackId);
        return null;
      });
    sourceUrls.set(trackId, p);
  }
  return p;
}

const within = <T,>(p: Promise<T>, ms: number, fallback: T) => Promise.race([p, new Promise<T>((r) => setTimeout(() => r(fallback), ms))]);

/** In the library (from any source) or only online; nothing while an online song is still being matched. */
function LibraryMark({ owned, provider }: { owned: boolean | null; provider?: string }) {
  if (owned === null) return null;
  return owned ? (
    <span title="In your library" aria-label="In your library" role="img" className="inline-flex shrink-0 text-emerald-400">
      <CircleCheck className="size-3.5" />
    </span>
  ) : (
    <span
      title={`Not in your library${provider ? ` (streams from ${providerLabel(provider)})` : ""}`}
      aria-label="Not in your library"
      role="img"
      className="inline-flex shrink-0 text-faint"
    >
      <Cloud className="size-3.5" />
    </span>
  );
}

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
  const match = useMatches((s) => (entry.remote ? s.matches[remoteKey(entry.remote)] : undefined));
  const menus = useMenus();
  if (!info) return null;
  const track = entry.track_id ? tracks[entry.track_id] : undefined;
  // An online song the library has (from any source) links to the library's copy.
  const lib = track ?? match?.library ?? undefined;
  const owned = entry.track_id ? true : entry.remote?.library_track_id || match?.library ? true : match ? false : null;
  const jump = () => usePlayer.getState().jump(index);
  const onMenu = async (e: React.MouseEvent) => {
    e.preventDefault();
    const own: MenuItem[] = [
      ...(current ? [] : [{ label: "Play from here", icon: <Play className="size-4" />, onSelect: jump }]),
      ...(onRemove ? [{ label: "Remove from queue", icon: <X className="size-4" />, onSelect: onRemove }] : []),
      { separator: true },
    ];
    if (track) {
      // The source's address is on the song's details: wait briefly for it, else go without.
      const sourceUrl = await within(librarySourceUrl(track.id), 600, null);
      menus.open(e, [...own, ...menus.trackItems([track], [], { playback: false, sourceUrl })], track.title);
    } else if (entry.remote) menus.open(e, [...own, ...menus.remoteItems([entry.remote], undefined, { playback: false })], entry.remote.title);
  };
  return (
    <li
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("group rounded-md hover:bg-white/5", isDragging && "relative z-10 bg-surface-3 shadow-xl", current && "bg-white/6")}
      onContextMenu={onMenu}
    >
      <div
        className="flex items-center gap-2 px-1.5 py-1.5 select-none active:cursor-grabbing"
        {...attributes}
        {...listeners}
        onDoubleClick={(e) => !current && !fromInteractive(e) && jump()}
        onClick={(e) => !current && isCoarsePointer() && !fromInteractive(e) && jump()}
      >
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
          <span className="flex items-center gap-1.5">
            {lib ? (
              <SongTitleLink button id={lib.id} title={info.title} className={cn("text-sm", current && "text-accent")} />
            ) : (
              <span dir="auto" className={cn("truncate text-sm", current && "text-accent")}>
                {info.title}
              </span>
            )}
            <LibraryMark owned={owned} provider={entry.remote?.provider} />
          </span>
          <span className="block truncate text-xs text-muted">
            {entry.remote && !lib ? <RemoteArtistLinks t={entry.remote} /> : <ArtistLinks artists={lib?.artists} fallback={info.artist} />}
            {entry.remote && <ProviderBadge provider={entry.remote.provider} className="ml-1.5 align-middle" />}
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
          <IconButton size="sm" label="Why this song?" active={why} aria-expanded={why} onClick={() => setWhy(!why)}>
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

/** A group heading in the queue (small: the panel is narrow). */
function QueueHeading({ children, action }: { children: React.ReactNode; action?: React.ReactNode }) {
  return (
    <div className="flex min-h-7 items-center px-2 pb-1">
      <h3 className="flex-1 truncate text-xs font-semibold tracking-wide text-muted uppercase">{children}</h3>
      {action}
    </div>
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
    // The whole row drags: a short move with a mouse, a press and hold on touch (so lists still scroll).
    useSensor(PointerSensor, { activationConstraint: isCoarsePointer() ? { delay: 250, tolerance: 6 } : { distance: 4 } }),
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

  const clearUpcoming = () => {
    const before = usePlayer.getState().queue;
    const n = upcoming.length;
    usePlayer.getState().clearUpcoming();
    toast(`Cleared ${n === 1 ? "1 song" : `${n} songs`} from the queue`, {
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
        {!embedded && (
          <IconButton size="sm" label="Close queue" onClick={close}>
            <X className="size-4" />
          </IconButton>
        )}
      </div>
      <div className={cn("min-h-0 flex-1 overflow-y-auto", embedded ? "" : "px-2 py-3")}>
        {queue.items.length === 0 ? (
          <Empty compact icon={<ListMusic className="size-8" />} title="The queue is empty" />
        ) : (
          <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
            <SortableContext items={queue.items.map((e) => e.uid)} strategy={verticalListSortingStrategy}>
              {showHistory && history.length > 0 && (
                <>
                  <QueueHeading>Previously played</QueueHeading>
                  <ul className="mb-3 opacity-70">
                    {history.map((e, i) => (
                      <QueueRow key={e.uid} entry={e} index={i} tracks={tracks} />
                    ))}
                  </ul>
                </>
              )}
              {cur >= 0 && queue.items[cur] && (
                <>
                  <QueueHeading>Now playing</QueueHeading>
                  <ul className="mb-3">
                    <QueueRow entry={queue.items[cur]} index={cur} tracks={tracks} current playing={playing} />
                  </ul>
                </>
              )}
              {priority.length > 0 && (
                <>
                  <QueueHeading>Next in queue</QueueHeading>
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
                  <QueueHeading
                    action={
                      <IconButton size="sm" label="Clear up next" onClick={clearUpcoming}>
                        <Trash2 className="size-3.5" />
                      </IconButton>
                    }
                  >
                    Up next · {rest.length} · {formatLongDuration(remainingMs)}
                  </QueueHeading>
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
