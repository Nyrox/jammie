import { Fragment } from "react";
import { Link } from "react-router";
import { History as HistoryIcon, MoreHorizontal, Play, SkipForward } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { PlayHistoryItem } from "@/api/types";
import { formatDuration } from "@/lib/format";
import { playList, playRemote } from "@/lib/playback";
import { useOffline } from "@/stores/net";
import { useNet } from "@/stores/net";
import { useInfiniteList } from "@/components/library/useInfiniteList";
import { useMenus } from "@/components/menus/menus";
import { ProviderBadge } from "@/components/library/Badges";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { RowLove, SongTitleLink } from "@/components/library/SongTitle";
import { RemoteArtistLinks, remoteAlbumPath } from "@/components/remote/RemoteItems";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
import { Badge, Cover, Empty, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";
import { useEffect, useRef } from "react";

const dayFmt = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" });
const timeFmt = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

export function HistoryPage() {
  const offline = useOffline();
  const pending = useNet((s) => s.outboxCount);
  const list = useInfiniteList(qk.plays, (cursor) => api.plays.list({ limit: 100, cursor }), !offline);
  const sentinel = useRef<HTMLDivElement>(null);
  const { loadMore } = list;
  useEffect(() => {
    if (!sentinel.current) return;
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && loadMore(), { rootMargin: "600px" });
    io.observe(sentinel.current);
    return () => io.disconnect();
  }, [loadMore]);

  if (offline) return <Empty icon={<HistoryIcon className="size-10" />} title="History needs a connection" />;
  if (list.query.isPending) return <Loading />;
  if (list.query.isError) return <ErrorState error={list.query.error} retry={() => void list.query.refetch()} />;

  let lastDay = "";
  return (
    <div>
      <PageHeader title="History" subtitle={pending ? `${pending} change(s) waiting to sync from this device` : undefined} />
      {list.items.length === 0 && <Empty icon={<HistoryIcon className="size-10" />} title="Nothing played yet" />}
      <div>
        {list.items.map((p) => {
          const day = dayFmt.format(p.started_at);
          const header = day !== lastDay;
          lastDay = day;
          return (
            <Fragment key={p.id}>
              {header && <h2 className="sticky top-14 z-10 mt-4 mb-1 bg-bg/90 py-2 text-sm font-semibold text-muted backdrop-blur">{day}</h2>}
              <HistoryRow p={p} />
            </Fragment>
          );
        })}
      </div>
      <div ref={sentinel} />
      {list.query.isFetchingNextPage && <Loading label="Loading more…" className="py-6" />}
    </div>
  );
}

function HistoryRow({ p }: { p: PlayHistoryItem }) {
  const menus = useMenus();
  const t = p.track;
  const r = p.remote;
  const title = t?.title ?? r?.title ?? "Unknown song";
  const play = () => (t ? playList([t], "now", null) : r ? playRemote([r]) : undefined);
  const onMenu = (e: React.MouseEvent) => (t ? menus.track(e, [t]) : r ? menus.remote(e, [r]) : undefined);
  return (
    <div
      className="group flex h-[52px] items-center gap-3 rounded-md px-2 text-sm select-none hover:bg-white/6"
      onDoubleClick={(e) => !fromInteractive(e) && play()}
      onClick={(e) => isCoarsePointer() && !fromInteractive(e) && play()}
      onContextMenu={onMenu}
    >
      <span className="w-12 shrink-0 text-xs text-muted tabular-nums">{timeFmt.format(p.started_at)}</span>
      <div className="relative shrink-0">
        <Cover hash={t?.cover} url={r?.artwork_url} alt="" seed={title} size={64} className="size-10" rounded="rounded" />
        <button
          type="button"
          aria-label={`Play ${title}`}
          onClick={play}
          className="absolute inset-0 flex items-center justify-center rounded bg-black/50 opacity-0 transition group-hover:opacity-100 focus-visible:opacity-100"
        >
          <Play className="size-4 fill-white" />
        </button>
      </div>
      <div className="min-w-0 flex-[2]">
        <div className="flex items-center gap-1.5">
          {t ? (
            <SongTitleLink id={t.id} title={title} className="font-medium" />
          ) : (
            <span dir="auto" className="truncate font-medium">
              {title}
            </span>
          )}
          {r && <ProviderBadge provider={r.provider} />}
        </div>
        <div className="truncate text-xs text-muted">
          {t ? <ArtistLinks artists={t.artists} fallback={t.artist_credit} /> : r ? <RemoteArtistLinks t={r} /> : null}
          {t ? (
            <>
              {" · "}
              <Link to={`/albums/${t.album_id}`} dir="auto" className="hover:text-white hover:underline">
                {t.album_title}
              </Link>
            </>
          ) : r?.album ? (
            <>
              {" · "}
              {r.album_id ? (
                <Link to={remoteAlbumPath({ provider: r.provider, id: r.album_id })} dir="auto" className="hover:text-white hover:underline">
                  {r.album}
                </Link>
              ) : (
                <span dir="auto">{r.album}</span>
              )}
            </>
          ) : null}
        </div>
      </div>
      <span className="hidden w-32 shrink-0 truncate text-xs text-faint md:block">{p.device_name}</span>
      <span className="w-20 shrink-0 text-right">
        {p.skipped ? (
          <Badge className="bg-white/5 text-white/50" title="Skipped">
            <SkipForward className="mr-0.5 size-3" /> skip
          </Badge>
        ) : !p.completed ? (
          <Badge className="bg-white/5 text-white/50" title="Partially played">
            partial
          </Badge>
        ) : null}
      </span>
      {t ? <RowLove t={t} /> : <span className="w-5 shrink-0" />}
      <span className="w-12 shrink-0 text-right text-xs text-muted tabular-nums" title="Listened">
        {formatDuration(p.ms_played)}
      </span>
      <button
        type="button"
        aria-label={`More actions for ${title}`}
        title="More actions"
        onClick={onMenu}
        className="shrink-0 rounded p-1 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
      >
        <MoreHorizontal className="size-4" />
      </button>
    </div>
  );
}
