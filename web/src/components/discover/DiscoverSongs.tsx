import { useEffect, useState } from "react";
import { InfoTip } from "@/components/ui/InfoTip";
import { useQuery } from "@tanstack/react-query";
import { toastFor } from "@/lib/notify";
import { Loader2, Play } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { errorMessage } from "@/api/client";
import type { DiscoverSongs, RadioTrack, RemoteTrack } from "@/api/types";
import { playRemote } from "@/lib/playback";
import { Button } from "@/components/ui/Button";
import { Section } from "@/components/ui/Misc";
import { RemoteTrackRow } from "@/components/remote/RemoteItems";
const toast = toastFor("playback");

type List = "missing" | "new";

const fetchPage = (list: List, page: number) => (list === "missing" ? api.recommendations.missingSongs(page) : api.recommendations.newSongs(page));

/**
 * A Discover song list made on the server. The first page is kept fresh in the background (the
 * previous one shows while a fresh one is made, and the page looks again until it's there);
 * "show more" fetches the next pages on request.
 */
export function usePagedSongs(list: List) {
  const q = useQuery({
    queryKey: qk.discoverSongs(list),
    queryFn: () => fetchPage(list, 0),
    staleTime: 5 * 60_000,
    refetchInterval: (query) => (query.state.data?.pending ? 8_000 : false),
  });
  const [more, setMore] = useState<RadioTrack[]>([]);
  const [page, setPage] = useState(1);
  const [loading, setLoading] = useState(false);
  const [done, setDone] = useState(false);
  const key = (s: RadioTrack) => (s.remote ? `${s.remote.provider}:${s.remote.id}` : "");
  const data: DiscoverSongs | undefined = q.data && {
    ...q.data,
    songs: [...q.data.songs, ...more.filter((s) => !q.data!.songs.some((x) => key(x) === key(s)))],
  };
  const loadMore = async () => {
    setLoading(true);
    try {
      const next = await fetchPage(list, page);
      setMore((m) => [...m, ...next.songs]);
      setPage(page + 1);
      if (next.songs.length === 0) setDone(true);
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setLoading(false);
    }
  };
  return { data, loadMore, loading, canLoadMore: !!q.data && !q.data.pending && !done };
}

/** Columns a responsive grid has at the current width (Tailwind breakpoints). */
export function useColumns(breakpoints: { md?: number; lg?: number; "2xl"?: number }): number {
  const pick = () => {
    const w = typeof window === "undefined" ? 1024 : window.innerWidth;
    if (w >= 1536 && breakpoints["2xl"]) return breakpoints["2xl"];
    if (w >= 1024 && breakpoints.lg) return breakpoints.lg;
    if (w >= 768 && breakpoints.md) return breakpoints.md;
    return 1;
  };
  const [cols, setCols] = useState(pick);
  useEffect(() => {
    const on = () => setCols(pick());
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  });
  return cols;
}

export const songTracks = (d: DiscoverSongs | undefined): RemoteTrack[] => (d?.songs ?? []).flatMap((s) => (s.remote ? [s.remote] : []));

export function PlayAllButton({ tracks }: { tracks: RemoteTrack[] }) {
  if (tracks.length === 0) return null;
  return (
    <Button size="sm" icon={<Play className="size-4 fill-current" />} onClick={() => playRemote(tracks, "now")}>
      Play all
    </Button>
  );
}

/** Songs in rows of the grid: `rows` at first, "Show more" adds as many (fetching when needed). */
export function SongList({ songs, rows = 6 }: { songs: ReturnType<typeof usePagedSongs>; rows?: number }) {
  const { data, loadMore, loading, canLoadMore } = songs;
  const cols = useColumns({ lg: 2 });
  const [shownRows, setShownRows] = useState(rows);
  if (!data) return null;
  const tracks = songTracks(data);
  const shown = shownRows * cols;
  const more = () => {
    setShownRows(shownRows + rows);
    if (shown + rows * cols > data.songs.length && canLoadMore) void loadMore();
  };
  return (
    <>
      {data.pending && (
        <p className="mb-2 flex items-center gap-2 text-xs text-muted">
          <Loader2 className="size-3.5 animate-spin" />
          {data.songs.length ? "Refreshing…" : "Finding songs…"}
        </p>
      )}
      <div className="grid grid-cols-1 gap-x-4 lg:grid-cols-2">
        {data.songs.slice(0, shown).map((s, i) =>
          s.remote ? (
            <RemoteTrackRow
              key={`${s.remote.provider}:${s.remote.id}`}
              t={s.remote}
              index={i}
              list={tracks}
              recommended
              extra={
                s.reasons[0] ? <InfoTip text={s.reasons.map((r) => r.label).join("\n")} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100" /> : undefined
              }
            />
          ) : null,
        )}
      </div>
      {(data.songs.length > shown || canLoadMore) && (
        <div className="mt-3">
          <Button size="sm" variant="ghost" loading={loading} onClick={more}>
            Show more
          </Button>
        </div>
      )}
    </>
  );
}

export function NewSongsSection() {
  const songs = usePagedSongs("new");
  const d = songs.data;
  if (!d || (d.songs.length === 0 && !d.pending)) return null;
  return (
    <Section title="Songs new to you" collapseKey="discover-new-songs" action={<PlayAllButton tracks={songTracks(d)} />}>
      <SongList songs={songs} />
    </Section>
  );
}
