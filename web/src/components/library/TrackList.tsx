import { memo, useCallback, useEffect, useRef } from "react";
import { Link } from "react-router";
import { fromInteractive } from "@/components/ui/hooks";
import { ArtistLinks } from "./ArtistLinks";
import { useVirtualizer } from "@tanstack/react-virtual";
import { CloudDownload, MoreHorizontal, Play } from "lucide-react";
import type { PlayContext, TrackSummary } from "@/api/types";
import { formatDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { useDownloads } from "@/stores/downloads";
import type { MenuItem } from "@/stores/ui";
import { useMenus } from "@/components/menus/menus";
import { Cover, Empty } from "@/components/ui/Misc";
import { useScrollElement } from "@/components/layout/ScrollContext";
import { ProviderBadges, QualityBadge } from "./Badges";
import { RowLove, SongTitleLink } from "./SongTitle";
import { useRowSelection } from "./useRowSelection";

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

/** Row height (fixed, for the virtual list): a bit taller on phones, where rows are tapped. */
const PHONE = typeof window !== "undefined" && window.matchMedia("(max-width: 639px)").matches;
const ROW = PHONE ? 60 : 52;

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
  const getScroll = useScrollElement();
  const listRef = useRef<HTMLDivElement>(null);

  const play = useCallback(
    (i: number) => {
      if (onPlay) onPlay(i);
      else usePlayer.getState().playTracks(tracks, i, context);
    },
    [tracks, context, onPlay],
  );

  const reveal = (i: number) => {
    if (virtual) virtualizer.scrollToIndex(i, { align: "auto" });
    else listRef.current?.querySelector(`[data-row="${i}"]`)?.scrollIntoView({ block: "nearest" });
  };
  const sel = useRowSelection(tracks, (t) => t.id, { play, reveal });
  const { selected, anchor } = sel;

  const onRowClick = (e: React.MouseEvent, i: number) => sel.onRowClick(e, i);

  const onMenu = (e: React.MouseEvent, i: number) => {
    const targets = sel.menuTargets(i);
    menus.track(e, targets, extraMenu?.(targets));
  };

  // Menu key / Shift+F10 fire `contextmenu` on the focused list itself (row right-clicks are
  // handled, and stopped, by the row). Open the menu for the selection under its anchor row.
  const onListMenu = (e: React.MouseEvent) => {
    if (e.target !== e.currentTarget || selected.size === 0) return;
    const chosen = sel.selectedItems();
    const el = listRef.current?.querySelector<HTMLElement>(`[data-row="${anchor.current ?? 0}"]`);
    const r = el?.getBoundingClientRect();
    e.preventDefault();
    menus.open(
      { clientX: r ? r.left + 48 : e.clientX, clientY: r ? r.bottom : e.clientY, type: "contextmenu", preventDefault() {}, stopPropagation() {} } as unknown as React.MouseEvent,
      menus.trackItems(chosen, extraMenu?.(chosen)),
      chosen.length === 1 ? chosen[0].title : `${chosen.length} songs`,
    );
  };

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

  if (tracks.length === 0) return <Empty compact title={emptyText} />;

  const digits = String(showNumber ? Math.max(1, ...tracks.map((t) => t.track_number ?? 1)) : tracks.length).length;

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
      digits={digits}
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
      onKeyDown={sel.onKeyDown}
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
  /** Widest number in the list, in digits: the column is just that wide. */
  digits: number;
  showPlays: boolean;
  showArtist: boolean;
  onClick: (e: React.MouseEvent, i: number) => void;
  onDouble: (i: number) => void;
  onMenu: (e: React.MouseEvent, i: number) => void;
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
  digits,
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
      onClick={(e) => onClick(e, i)}
      onDoubleClick={(e) => {
        // Double-clicking the heart or a link must not also start playback.
        if (!fromInteractive(e)) onDouble(i);
      }}
      onContextMenu={(e) => onMenu(e, i)}
      style={{ height: ROW }}
      className={cn(
        "group flex cursor-default items-center gap-3 rounded-md px-1 text-[15px] select-none active:bg-white/8 sm:px-2 sm:text-sm",
        selected ? "bg-white/12" : "hover:bg-white/6",
        t.quality.tier === "none" && "opacity-50",
      )}
    >
      {/* Phones: no number column (the playing song shows in the accent colour). */}
      <div
        style={{ width: `max(1rem, ${digits}ch)` }}
        className="-mr-1 hidden shrink-0 items-center justify-end text-muted tabular-nums sm:flex"
      >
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
      {showCover && <Cover hash={t.cover} alt={t.album_title} seed={t.album_id} size={128} className="size-11 shrink-0 sm:size-9" rounded="rounded" />}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <SongTitleLink id={t.id} title={t.title} className={cn("font-medium", current && "text-accent")} />
          {t.is_bonus && <span className="shrink-0 text-[10px] text-faint uppercase">bonus</span>}
          <span className="hidden items-center gap-2 sm:flex">
            <QualityBadge q={t.quality} compact />
            <ProviderBadges providers={t.providers} max={2} />
          </span>
          {downloaded && <CloudDownload className="size-3.5 shrink-0 text-emerald-400" aria-label="Downloaded" />}
        </div>
        {showArtist && (
          <div className="truncate text-[13px] text-muted sm:text-xs">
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
      <span className="hidden sm:contents">
        <RowLove t={t} selected={selected} />
      </span>
      <span className="hidden w-12 shrink-0 text-right text-xs text-muted tabular-nums sm:block">{formatDuration(t.duration_ms)}</span>
      <button
        type="button"
        aria-label="More actions"
        onClick={(e) => {
          e.stopPropagation();
          onMenu(e, i);
        }}
        className={cn(
          "shrink-0 rounded p-2 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 sm:p-1 [@media(pointer:coarse)]:opacity-100",
          selected && "opacity-100",
        )}
      >
        <MoreHorizontal className="size-4" />
      </button>
    </div>
  );
});
