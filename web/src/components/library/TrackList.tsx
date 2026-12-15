import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
import { ArtistLinks } from "./ArtistLinks";
import { useVirtualizer } from "@tanstack/react-virtual";
import { CloudDownload, Heart, MoreHorizontal, Play } from "lucide-react";
import type { PlayContext, TrackSummary } from "@/api/types";
import { formatDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { setLoved } from "@/offline/actions";
import { usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { useDownloads } from "@/stores/downloads";
import type { MenuItem } from "@/stores/ui";
import { useMenus } from "@/components/menus/menus";
import { Cover } from "@/components/ui/Misc";
import { useScrollElement } from "@/components/layout/ScrollContext";
import { ProviderBadges, QualityBadge } from "./Badges";

export interface TrackListProps {
  tracks: TrackSummary[];
  context?: PlayContext | null;
  showCover?: boolean;
  showAlbum?: boolean;
  showNumber?: boolean;
  showPlays?: boolean;
  showArtist?: boolean;
  /** Virtualise against the page scroll container (long lists). */
  virtual?: boolean;
  onEndReached?: () => void;
  /** Extra context menu items for the selected tracks (e.g. remove from playlist). */
  extraMenu?: (tracks: TrackSummary[]) => MenuItem[];
  /** Override play behaviour (e.g. playlists containing remote entries). */
  onPlay?: (index: number) => void;
  /** Leading column content override (e.g. drag handle). */
  dense?: boolean;
  emptyText?: string;
}

const ROW = 52;

export function useIsCurrent() {
  const cur = usePlayer((s) => Q.current(s.queue)?.track_id ?? null);
  const playing = usePlayer((s) => s.playing);
  return { cur, playing };
}

export function NowPlayingEq({ playing }: { playing: boolean }) {
  return (
    <span className={cn("jm-eq inline-flex h-3 items-end", !playing && "paused")} aria-label="Now playing">
      <span />
      <span />
      <span />
    </span>
  );
}

export function TrackList({
  tracks,
  context = null,
  showCover = true,
  showAlbum = true,
  showNumber = false,
  showPlays = false,
  showArtist = true,
  virtual = false,
  onEndReached,
  extraMenu,
  onPlay,
  emptyText = "No songs",
}: TrackListProps) {
  const menus = useMenus();
  const { cur, playing } = useIsCurrent();
  const downloaded = useDownloads((s) => s.downloaded);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const anchor = useRef<number | null>(null);
  const coarse = useMemo(isCoarsePointer, []);
  const getScroll = useScrollElement();
  const listRef = useRef<HTMLDivElement>(null);

  const play = useCallback(
    (i: number) => {
      if (onPlay) onPlay(i);
      else usePlayer.getState().playTracks(tracks, i, context);
    },
    [tracks, context, onPlay],
  );

  const onRowClick = (e: React.MouseEvent, i: number, t: TrackSummary) => {
    if (coarse && !e.shiftKey && !e.metaKey && !e.ctrlKey) {
      play(i);
      return;
    }
    const next = new Set(selected);
    if (e.shiftKey && anchor.current !== null) {
      const [a, b] = [Math.min(anchor.current, i), Math.max(anchor.current, i)];
      for (let k = a; k <= b; k++) next.add(tracks[k].id);
    } else if (e.metaKey || e.ctrlKey) {
      if (next.has(t.id)) next.delete(t.id);
      else next.add(t.id);
      anchor.current = i;
    } else {
      next.clear();
      next.add(t.id);
      anchor.current = i;
    }
    setSelected(next);
  };

  const onMenu = (e: React.MouseEvent, t: TrackSummary) => {
    const sel = selected.has(t.id) ? tracks.filter((x) => selected.has(x.id)) : [t];
    if (!selected.has(t.id)) setSelected(new Set([t.id]));
    menus.track(e, sel, extraMenu?.(sel));
  };

  const reveal = (i: number) => {
    if (virtual) virtualizer.scrollToIndex(i, { align: "auto" });
    else listRef.current?.querySelector(`[data-row="${i}"]`)?.scrollIntoView({ block: "nearest" });
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.target !== e.currentTarget) return; // keys on buttons/links inside rows
    if ((e.key === "a" || e.key === "A") && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      setSelected(new Set(tracks.map((t) => t.id)));
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Home" || e.key === "End") {
      // Move the selection like a desktop list; Shift extends it from the anchor.
      e.preventDefault();
      const cur = anchor.current ?? -1;
      const last = tracks.length - 1;
      const next =
        e.key === "Home" ? 0 : e.key === "End" ? last : e.key === "ArrowDown" ? Math.min(last, cur + 1) : Math.max(0, cur < 0 ? 0 : cur - 1);
      if (e.shiftKey && anchor.current !== null) {
        const n = new Set(selected);
        n.add(tracks[next].id);
        setSelected(n);
      } else setSelected(new Set([tracks[next].id]));
      anchor.current = next;
      reveal(next);
      return;
    }
    if (selected.size === 0) return;
    const idx = tracks.findIndex((t) => selected.has(t.id));
    if (e.key === "Enter" && idx >= 0) {
      e.preventDefault();
      play(anchor.current !== null && selected.has(tracks[anchor.current]?.id) ? anchor.current : idx);
    } else if (e.key === "Escape") setSelected(new Set());
  };

  // Menu key / Shift+F10 fire `contextmenu` on the focused list itself (row right-clicks are
  // handled, and stopped, by the row). Open the menu for the selection under its anchor row.
  const onListMenu = (e: React.MouseEvent) => {
    if (e.target !== e.currentTarget || selected.size === 0) return;
    const sel = tracks.filter((t) => selected.has(t.id));
    const el = listRef.current?.querySelector<HTMLElement>(`[data-row="${anchor.current ?? 0}"]`);
    const r = el?.getBoundingClientRect();
    e.preventDefault();
    menus.open(
      { clientX: r ? r.left + 48 : e.clientX, clientY: r ? r.bottom : e.clientY, type: "contextmenu", preventDefault() {}, stopPropagation() {} } as unknown as React.MouseEvent,
      menus.trackItems(sel, extraMenu?.(sel)),
      sel.length === 1 ? sel[0].title : `${sel.length} tracks`,
    );
  };

  // Clear selection when the list changes identity substantially.
  useEffect(() => {
    setSelected((s) => (s.size ? new Set([...s].filter((id) => tracks.some((t) => t.id === id))) : s));
  }, [tracks]);

  const virtualizer = useVirtualizer({
    count: tracks.length,
    getScrollElement: getScroll,
    estimateSize: () => ROW,
    overscan: 12,
    scrollMargin: listRef.current?.offsetTop ?? 0,
    enabled: virtual,
  });

  const items = virtual ? virtualizer.getVirtualItems() : null;
  const last = items?.[items.length - 1];
  useEffect(() => {
    if (!onEndReached) return;
    if (virtual) {
      if (last && last.index >= tracks.length - 20) onEndReached();
    }
  }, [last, tracks.length, onEndReached, virtual]);

  // Non-virtual lists: sentinel for infinite loading.
  const sentinel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (virtual || !onEndReached || !sentinel.current) return;
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && onEndReached(), {
      rootMargin: "600px",
    });
    io.observe(sentinel.current);
    return () => io.disconnect();
  }, [virtual, onEndReached]);

  if (tracks.length === 0) return <p className="py-8 text-center text-sm text-muted">{emptyText}</p>;

  const row = (t: TrackSummary, i: number) => (
    <TrackRow
      key={t.id + ":" + i}
      t={t}
      i={i}
      current={cur === t.id}
      playing={playing}
      selected={selected.has(t.id)}
      downloaded={downloaded.has(t.id)}
      showCover={showCover}
      showAlbum={showAlbum}
      showNumber={showNumber}
      showPlays={showPlays}
      showArtist={showArtist}
      onClick={onRowClick}
      onDouble={play}
      onMenu={onMenu}
    />
  );

  return (
    <div
      ref={listRef}
      role="grid"
      aria-rowcount={tracks.length}
      aria-multiselectable
      tabIndex={0}
      onKeyDown={onKeyDown}
      onContextMenu={onListMenu}
      className="rounded-md outline-none focus-visible:ring-2 focus-visible:ring-accent/50"
    >
      {virtual && items ? (
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {items.map((v) => (
            <div
              key={v.key}
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                right: 0,
                height: v.size,
                transform: `translateY(${v.start - virtualizer.options.scrollMargin}px)`,
              }}
            >
              {row(tracks[v.index], v.index)}
            </div>
          ))}
        </div>
      ) : (
        tracks.map(row)
      )}
      {!virtual && onEndReached && <div ref={sentinel} />}
    </div>
  );
}

interface RowProps {
  t: TrackSummary;
  i: number;
  current: boolean;
  playing: boolean;
  selected: boolean;
  downloaded: boolean;
  showCover: boolean;
  showAlbum: boolean;
  showNumber: boolean;
  showPlays: boolean;
  showArtist: boolean;
  onClick: (e: React.MouseEvent, i: number, t: TrackSummary) => void;
  onDouble: (i: number) => void;
  onMenu: (e: React.MouseEvent, t: TrackSummary) => void;
}

const TrackRow = memo(function TrackRow({
  t,
  i,
  current,
  playing,
  selected,
  downloaded,
  showCover,
  showAlbum,
  showNumber,
  showPlays,
  showArtist,
  onClick,
  onDouble,
  onMenu,
}: RowProps) {
  return (
    <div
      role="row"
      aria-selected={selected}
      aria-rowindex={i + 1}
      data-row={i}
      onClick={(e) => onClick(e, i, t)}
      onDoubleClick={(e) => {
        // Double-clicking the heart or a link must not also start playback.
        if (!fromInteractive(e)) onDouble(i);
      }}
      onContextMenu={(e) => onMenu(e, t)}
      className={cn(
        "group flex h-[52px] cursor-default items-center gap-3 rounded-md px-2 text-sm select-none",
        selected ? "bg-white/12" : "hover:bg-white/6",
        t.quality.tier === "none" && "opacity-50",
      )}
    >
      <div className="flex w-8 shrink-0 items-center justify-center text-muted tabular-nums">
        {current ? (
          <NowPlayingEq playing={playing} />
        ) : (
          <>
            <span className="group-hover:hidden">{showNumber ? (t.track_number ?? "–") : i + 1}</span>
            <button
              type="button"
              aria-label={`Play ${t.title}`}
              onClick={(e) => {
                e.stopPropagation();
                onDouble(i);
              }}
              className="hidden rounded text-white group-hover:block hover:text-accent"
            >
              <Play className="size-4 fill-current" />
            </button>
          </>
        )}
      </div>
      {showCover && <Cover hash={t.cover} alt={t.album_title} seed={t.album_id} size={64} className="size-9 shrink-0" rounded="rounded" />}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span dir="auto" className={cn("truncate font-medium", current && "text-accent")}>
            {t.title}
          </span>
          {t.is_bonus && <span className="shrink-0 text-[10px] text-faint uppercase">bonus</span>}
          <QualityBadge q={t.quality} compact />
          <ProviderBadges providers={t.providers} max={2} />
          {downloaded && <CloudDownload className="size-3.5 shrink-0 text-emerald-400" aria-label="Downloaded" />}
        </div>
        {showArtist && (
          <div className="truncate text-xs text-muted">
            <ArtistLinks artists={t.artists} fallback={t.artist_credit} />
          </div>
        )}
      </div>
      {showAlbum && (
        <Link
          to={`/albums/${t.album_id}`}
          dir="auto"
          onClick={(e) => e.stopPropagation()}
          className="hidden w-[28%] min-w-0 truncate text-muted hover:text-white hover:underline md:block"
        >
          {t.album_title}
        </Link>
      )}
      {showPlays && <span className="hidden w-14 shrink-0 text-right text-xs text-muted tabular-nums sm:block">{t.play_count}</span>}
      <button
        type="button"
        aria-label={t.loved ? "Unlove" : "Love"}
        aria-pressed={t.loved}
        onClick={(e) => {
          e.stopPropagation();
          void setLoved("track", t.id, !t.loved);
        }}
        className={cn(
          "shrink-0 rounded p-0.5",
          t.loved ? "text-pink-500 hover:text-pink-400" : "text-white/40 opacity-0 group-hover:opacity-100 hover:text-white focus-visible:opacity-100",
          selected && "opacity-100",
        )}
      >
        <Heart className={cn("size-4", t.loved && "fill-current")} />
      </button>
      <span className="w-12 shrink-0 text-right text-xs text-muted tabular-nums">{formatDuration(t.duration_ms)}</span>
      <button
        type="button"
        aria-label="More actions"
        onClick={(e) => {
          e.stopPropagation();
          onMenu(e, t);
        }}
        className={cn(
          "shrink-0 rounded p-1 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100",
          selected && "opacity-100",
        )}
      >
        <MoreHorizontal className="size-4" />
      </button>
    </div>
  );
});
