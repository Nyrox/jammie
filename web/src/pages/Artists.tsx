import { useQuery } from "@tanstack/react-query";
import { Dices, Mic2 } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { ArtistSort } from "@/api/types";
import { useOffline } from "@/stores/net";
import { useDownloads } from "@/stores/downloads";
import { offlineArtists } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { ArtistCard } from "@/components/library/Cards";
import { FilterBox, LetterBar, SortControls } from "@/components/library/ListControls";
import { VirtualGrid } from "@/components/library/VirtualGrid";
import { useInfiniteList, useListParams } from "@/components/library/useInfiniteList";
import { IconButton } from "@/components/ui/Button";
import { Empty, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";
import { plural } from "@/lib/format";

const SORTS: { value: ArtistSort; label: string }[] = [
  { value: "name", label: "Name" },
  { value: "added", label: "Date added" },
  { value: "played", label: "Most played" },
  { value: "last_played", label: "Date played" },
  { value: "album_count", label: "Album count" },
  { value: "track_count", label: "Track count" },
  { value: "rating", label: "Rating" },
  { value: "random", label: "Random" },
];

export function ArtistsPage() {
  const offline = useOffline();
  const p = useListParams<ArtistSort>("artists", "name");
  const params = { sort: p.sort, order: p.order, q: p.q || undefined, letter: p.letter ?? undefined, seed: p.sort === "random" ? p.seed : undefined, limit: 120 };
  const list = useInfiniteList(qk.artists(params), (cursor) => api.artists.list({ ...params, cursor }), !offline);
  const letters = useQuery({
    queryKey: qk.artistLetters({ q: p.q }),
    queryFn: () => api.artists.letters({ q: p.q || undefined, sort: "name" }),
    enabled: !offline && p.sort === "name",
    staleTime: 5 * 60_000,
  });
  const downloaded = useDownloads((s) => s.downloaded);
  const offlineItems = useLiveQuery(() => offlineArtists({ q: p.q, downloadedOnly: downloaded }), [p.q, downloaded], offline);

  const items = offline ? (offlineItems ?? []) : list.items;
  const total = offline ? items.length : list.total;

  return (
    <div>
      <PageHeader
        title="Artists"
        subtitle={total != null ? plural(total, "artist") : undefined}
        actions={
          <>
            {p.sort === "random" && (
              <IconButton label="Reshuffle" onClick={p.reshuffle}>
                <Dices className="size-4" />
              </IconButton>
            )}
            {!offline && <SortControls options={SORTS} sort={p.sort} order={p.order} onChange={p.setSort} />}
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <FilterBox value={p.q} onChange={p.setQ} placeholder="Filter artists… e.g. genre:jazz country:JP" />
          {!offline && p.sort === "name" && <LetterBar index={letters.data} value={p.letter} onChange={p.setLetter} />}
        </div>
      </PageHeader>
      {!offline && list.query.isPending ? (
        <Loading />
      ) : !offline && list.query.isError ? (
        <ErrorState error={list.query.error} retry={() => void list.query.refetch()} />
      ) : items.length === 0 ? (
        <Empty icon={<Mic2 className="size-10" />} title="No artists">
          {p.q || p.letter ? "Nothing matches this filter." : "Import some music to get started."}
        </Empty>
      ) : (
        <VirtualGrid items={items} getKey={(a) => a.id} minWidth={150} extraHeight={48} onEndReached={list.loadMore} render={(a) => <ArtistCard artist={a} />} />
      )}
      {list.query.isFetchingNextPage && <Loading label="Loading more…" className="py-6" />}
    </div>
  );
}

