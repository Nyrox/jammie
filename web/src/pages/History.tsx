import { useDownloads } from "@/stores/downloads";
import { plural } from "@/lib/format";
import { Fragment } from "react";
import { Link } from "react-router";
import { CloudDownload, History as HistoryIcon, MoreHorizontal, Play, SkipForward } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { PlayHistoryItem } from "@/api/types";
import { formatDuration } from "@/lib/format";
import { playList, playRemote } from "@/lib/playback";
import { useOffline } from "@/stores/net";
import { useNet } from "@/stores/net";
import { useInfiniteList } from "@/components/library/useInfiniteList";
import { useMenus } from "@/components/menus/menus";
import { ProviderBadge, ProviderBadges, QualityBadge } from "@/components/library/Badges";
import { IconButton } from "@/components/ui/Button";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { RowLove, SongTitleLink } from "@/components/library/SongTitle";
import { RemoteAlbumLink, RemoteArtistLinks } from "@/components/remote/RemoteItems";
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
      <PageHeader title="History" subtitle={pending ? `${plural(pending, "change")} waiting to sync` : undefined} />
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
  const downloaded = useDownloads((st) => !!t && st.downloaded.has(t.id));
  const play = () => (t ? playList([t], "now", null) : r ? playRemote([r]) : undefined);
  const onMenu = (e: React.MouseEvent) => (t ? menus.track(e, [t]) : r ? menus.remote(e, [r]) : undefined);
  return (
    // Laid out like the library's song rows (TrackList), with the time played in front.
    <div
      className="group flex h-[60px] items-center gap-3 rounded-md px-1 text-[15px] select-none hover:bg-white/6 active:bg-white/8 sm:h-[52px] sm:pl-0 sm:text-sm"
      onDoubleClick={(e) => !fromInteractive(e) && play()}
      onClick={(e) => isCoarsePointer() && !fromInteractive(e) && play()}
      onContextMenu={onMenu}
    >
      <span className="hidden w-12 shrink-0 items-center justify-end text-xs text-muted tabular-nums sm:flex">
        <span className="group-hover:hidden">{timeFmt.format(p.started_at)}</span>
        <button type="button" aria-label={`Play ${title}`} onClick={play} className="hidden text-white group-hover:block hover:text-accent">
          <Play className="size-4 fill-current" />
        </button>
      </span>
      <Cover hash={t?.cover} url={r?.artwork_url} alt="" seed={title} size={128} className="size-11 shrink-0 sm:size-9" rounded="rounded" />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          {t ? (
            <SongTitleLink id={t.id} title={title} className="font-medium" />
          ) : (
            <span dir="auto" className="truncate font-medium">
              {title}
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
        <div className="truncate text-[13px] text-muted sm:text-xs">
          {t ? <ArtistLinks artists={t.artists} fallback={t.artist_credit} /> : r ? <RemoteArtistLinks t={r} /> : null}
        </div>
      </div>
      <div className="hidden w-[28%] min-w-0 truncate text-muted md:block">
        {t ? (
          <Link to={`/albums/${t.album_id}`} dir="auto" className="hover:text-white hover:underline">
            {t.album_title}
          </Link>
        ) : r ? (
          <RemoteAlbumLink t={r} />
        ) : null}
      </div>
      <span className="hidden w-32 shrink-0 truncate text-xs text-faint lg:block">{p.device_name}</span>
      <span className="hidden w-16 shrink-0 text-right sm:block">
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
      <span className="hidden sm:contents">{t ? <RowLove t={t} /> : <span className="w-7 shrink-0" />}</span>
      <span className="hidden w-12 shrink-0 text-right text-xs text-muted tabular-nums sm:block" title="Listened">
        {formatDuration(p.ms_played)}
      </span>
      <IconButton size="sm" label="More actions" onClick={onMenu} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100">
        <MoreHorizontal className="size-4" />
      </IconButton>
    </div>
  );
}
