import { Dices, Music, Play, Shuffle } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { TrackSort } from "@/api/types";
import { useOffline } from "@/stores/net";
import { useDownloads } from "@/stores/downloads";
import { usePlayer } from "@/stores/player";
import { offlineTracks } from "@/offline/library";
import { plural } from "@/lib/format";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { FilterBox, LetterBar, SortControls } from "@/components/library/ListControls";
import { TrackList } from "@/components/library/TrackList";
import { useInfiniteList, useListParams } from "@/components/library/useInfiniteList";
import { Button, IconButton } from "@/components/ui/Button";
import { Empty, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";
const toast = toastFor("library");

const SORTS: { value: TrackSort; label: string }[] = [
  { value: "title", label: "Title" },
  { value: "artist", label: "Artist" },
  { value: "album", label: "Album" },
  { value: "year", label: "Year" },
  { value: "added", label: "Date added" },
  { value: "played", label: "Most played" },
  { value: "last_played", label: "Date played" },
  { value: "rating", label: "Rating" },
  { value: "duration", label: "Duration" },
  { value: "random", label: "Random" },
];

export function SongsPage() {
  const offline = useOffline();
  const p = useListParams<TrackSort>("songs", "artist");
  const params = { sort: p.sort, order: p.order, q: p.q || undefined, letter: p.letter ?? undefined, seed: p.sort === "random" ? p.seed : undefined, limit: 200 };
  const list = useInfiniteList(qk.tracks(params), (cursor) => api.tracks.list({ ...params, cursor }), !offline);
  const downloaded = useDownloads((s) => s.downloaded);
  const offlineItems = useLiveQuery(() => offlineTracks({ q: p.q, downloadedOnly: downloaded }), [p.q, downloaded], offline);
  const tracks = offline ? (offlineItems ?? []) : list.items;
  const total = offline ? tracks.length : list.total;
  const context = { kind: "queue", id: null };

  const shuffleAll = async () => {
    if (offline) {
      usePlayer.getState().playTracks(tracks, 0, context, { shuffle: true });
      return;
    }
    try {
      const page = await api.tracks.list({ q: p.q || undefined, sort: "random", seed: Math.floor(Math.random() * 2 ** 31), limit: 500 });
      usePlayer.getState().playTracks(page.items, 0, context, { shuffle: false });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  return (
    <div>
      <PageHeader
        title="Songs"
        subtitle={total != null ? plural(total, "song") : undefined}
        actions={
          <>
            <Button variant="primary" icon={<Play className="size-4 fill-current" />} disabled={!tracks.length} onClick={() => usePlayer.getState().playTracks(tracks, 0, context)}>
              Play
            </Button>
            <Button icon={<Shuffle className="size-4" />} disabled={!tracks.length} onClick={() => void shuffleAll()}>
              Shuffle
            </Button>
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
          <FilterBox value={p.q} onChange={p.setQ} placeholder="Filter songs…" />
          {!offline && (p.sort === "title" || p.sort === "artist" || p.sort === "album") && <LetterBar value={p.letter} onChange={p.setLetter} />}
        </div>
      </PageHeader>
      {!offline && list.query.isPending ? (
        <Loading />
      ) : !offline && list.query.isError ? (
        <ErrorState error={list.query.error} retry={() => void list.query.refetch()} />
      ) : tracks.length === 0 ? (
        <Empty icon={<Music className="size-10" />} title="No songs">
          {p.q || p.letter ? "Nothing matches this filter." : "Import some music to get started."}
        </Empty>
      ) : (
        <TrackList tracks={tracks} context={context} virtual onEndReached={list.loadMore} />
      )}
      {list.query.isFetchingNextPage && <Loading label="Loading more…" className="py-6" />}
    </div>
  );
}
