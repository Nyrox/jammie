import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "react-router";
import { Dices, Disc, Disc3, LayoutGrid, List, MoreHorizontal, Play } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { AlbumSort, AlbumSummary } from "@/api/types";
import { useOffline } from "@/stores/net";
import { useDownloads } from "@/stores/downloads";
import { useUi } from "@/stores/ui";
import { offlineAlbums } from "@/offline/library";
import { playAlbum } from "@/lib/playback";
import { albumTypeLabel, formatLongDuration, plural, relativeTime } from "@/lib/format";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { AlbumCard } from "@/components/library/Cards";
import { FilterBox, LetterBar, SortControls } from "@/components/library/ListControls";
import { VirtualGrid, VirtualList } from "@/components/library/VirtualGrid";
import { useInfiniteList, useListParams } from "@/components/library/useInfiniteList";
import { ProviderBadges, QualityBadge } from "@/components/library/Badges";
import { useMenus } from "@/components/menus/menus";
import { IconButton } from "@/components/ui/Button";
import { Cover, Empty, ErrorState, Loading, PageHeader, Rating } from "@/components/ui/Misc";
import { setRating } from "@/offline/actions";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { fromInteractive } from "@/components/ui/hooks";

const SORTS: { value: AlbumSort; label: string }[] = [
  { value: "title", label: "Title" },
  { value: "artist", label: "Artist" },
  { value: "year", label: "Year" },
  { value: "added", label: "Date added" },
  { value: "played", label: "Most played" },
  { value: "last_played", label: "Date played" },
  { value: "rating", label: "Rating" },
  { value: "duration", label: "Duration" },
  { value: "complete", label: "Completeness" },
  { value: "random", label: "Random" },
];

export function AlbumsPage() {
  const offline = useOffline();
  const p = useListParams<AlbumSort>("albums", "artist");
  const view = useUi((s) => s.albumView);
  const showSingles = useUi((s) => s.albumSingles);
  const q = albumQuery(p.q, showSingles);
  const params = { sort: p.sort, order: p.order, q, letter: p.letter ?? undefined, seed: p.sort === "random" ? p.seed : undefined, limit: 120 };
  const list = useInfiniteList(qk.albums(params), (cursor) => api.albums.list({ ...params, cursor }), !offline);
  const letterSort = p.sort === "title" || p.sort === "artist";
  const letters = useQuery({
    queryKey: qk.albumLetters({ q, sort: p.sort }),
    queryFn: () => api.albums.letters({ q, sort: p.sort }),
    enabled: !offline && letterSort,
    staleTime: 5 * 60_000,
  });
  const downloaded = useDownloads((s) => s.downloaded);
  const offSort = p.sort === "title" || p.sort === "artist" || p.sort === "year" || p.sort === "added" ? p.sort : "added";
  const offlineItems = useLiveQuery(
    async () => (await offlineAlbums({ q: p.q, downloadedOnly: downloaded }, offSort)).filter((a) => showSingles || (a.album_type !== "single" && a.track_count !== 1)),
    [p.q, downloaded, offSort, showSingles],
    offline,
  );
  const items = offline ? (offlineItems ?? []) : list.items;
  const total = offline ? items.length : list.total;

  return (
    <div>
      <PageHeader
        title="Albums"
        subtitle={total != null ? plural(total, "album") : undefined}
        actions={
          <>
            {p.sort === "random" && (
              <IconButton label="Reshuffle" onClick={p.reshuffle}>
                <Dices className="size-4" />
              </IconButton>
            )}
            {!offline && <SortControls options={SORTS} sort={p.sort} order={p.order} onChange={p.setSort} />}
            <IconButton
              label={showSingles ? "Hide singles" : "Show singles"}
              aria-pressed={showSingles}
              active={showSingles}
              onClick={() => useUi.getState().setAlbumSingles(!showSingles)}
            >
              <Disc className="size-4" />
            </IconButton>
            <IconButton label={view === "grid" ? "List view" : "Grid view"} onClick={() => useUi.getState().setAlbumView(view === "grid" ? "list" : "grid")}>
              {view === "grid" ? <List className="size-4" /> : <LayoutGrid className="size-4" />}
            </IconButton>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <FilterBox value={p.q} onChange={p.setQ} placeholder="Filter albums… e.g. year:1990..1999 type:ep is:lossless" />
          {!offline && letterSort && <LetterBar index={letters.data} value={p.letter} onChange={p.setLetter} />}
        </div>
      </PageHeader>
      {!offline && list.query.isPending ? (
        <Loading />
      ) : !offline && list.query.isError ? (
        <ErrorState error={list.query.error} retry={() => void list.query.refetch()} />
      ) : items.length === 0 ? (
        <Empty icon={<Disc3 className="size-10" />} title="No albums">
          {p.q || p.letter
            ? "Nothing matches this filter."
            : offline
              ? "Nothing downloaded on this device."
              : showSingles
                ? "Import some music to get started."
                : "Singles are hidden here; the disc button shows them."}
        </Empty>
      ) : view === "grid" ? (
        <VirtualGrid items={items} getKey={(a) => a.id} onEndReached={list.loadMore} render={(a) => <AlbumCard album={a} />} />
      ) : (
        <VirtualList items={items} rowHeight={60} getKey={(a) => a.id} onEndReached={list.loadMore} render={(a) => <AlbumRow a={a} />} />
      )}
      {list.query.isFetchingNextPage && <Loading label="Loading more…" className="py-6" />}
    </div>
  );
}

/**
 * The server filter for the Albums page: singles (`is:single`: typed single, or a complete
 * one-track release such as a remix single or a lone downloaded song) are left out unless they
 * are switched on or the filter already asks for a release type (`type:single` must still find them).
 */
export function albumQuery(q: string, showSingles: boolean): string | undefined {
  const typed = /(^|\s)-?(type:|is:single\b)/i.test(q);
  const full = showSingles || typed ? q.trim() : `${q.trim()} -is:single`.trim();
  return full || undefined;
}

export function AlbumRow({ a }: { a: AlbumSummary }) {
  const menus = useMenus();
  const navigate = useNavigate();
  return (
    // Like the grid: the whole row opens the album; play/more are explicit buttons.
    <div
      className="group flex h-[56px] cursor-pointer items-center gap-3 rounded-md px-2 text-sm hover:bg-white/6"
      onContextMenu={(e) => menus.album(e, a)}
      onClick={(e) => {
        if (!fromInteractive(e)) navigate(`/albums/${a.id}`);
      }}
    >
      <div className="relative shrink-0">
        <Cover hash={a.cover} alt={a.title} seed={a.id} size={64} className="size-11" rounded="rounded" />
        <button
          type="button"
          aria-label={`Play ${a.title}`}
          onClick={() => void playAlbum(a.id)}
          className="absolute inset-0 flex items-center justify-center rounded bg-black/50 opacity-0 transition group-hover:opacity-100 focus-visible:opacity-100"
        >
          <Play className="size-4 fill-white" />
        </button>
      </div>
      <div className="min-w-0 flex-[3]">
        <Link to={`/albums/${a.id}`} dir="auto" className="block truncate font-medium hover:underline">
          {a.title}
        </Link>
        <div className="truncate text-xs text-muted">
          <ArtistLinks artists={a.artists} fallback={a.artist_credit} />
        </div>
      </div>
      <div className="hidden w-20 shrink-0 text-muted md:block">{a.year ?? ""}</div>
      <div className="hidden w-24 shrink-0 text-xs text-muted lg:block">{albumTypeLabel(a.album_type)}</div>
      <div className="hidden shrink-0 items-center gap-1 lg:flex">
        <QualityBadge q={a.quality} compact />
        <ProviderBadges providers={a.providers} max={2} />
      </div>
      <div className="hidden shrink-0 md:block" onClick={(e) => e.stopPropagation()}>
        <Rating size="sm" value={a.rating} onChange={(v) => void setRating("album", a.id, v)} />
      </div>
      <div className="hidden w-24 shrink-0 text-right text-xs text-muted xl:block">{relativeTime(a.added_at)}</div>
      <div className="w-20 shrink-0 text-right text-xs text-muted tabular-nums">
        {a.track_count} · {formatLongDuration(a.duration_ms)}
      </div>
      <button
        type="button"
        aria-label={`More actions for ${a.title}`}
        title="More actions"
        onClick={(e) => menus.album(e, a)}
        className="shrink-0 rounded p-1 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
      >
        <MoreHorizontal className="size-4" />
      </button>
    </div>
  );
}
