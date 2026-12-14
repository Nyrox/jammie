import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Play } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { errorMessage } from "@/api/client";
import type { DiscoverSongs, RadioTrack, RemoteTrack } from "@/api/types";
import { playRemote } from "@/lib/playback";
import { Button } from "@/components/ui/Button";
import { Section } from "@/components/ui/Misc";
import { RemoteTrackRow } from "@/components/remote/RemoteItems";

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

export const songTracks = (d: DiscoverSongs | undefined): RemoteTrack[] => (d?.songs ?? []).flatMap((s) => (s.remote ? [s.remote] : []));

export function PlayAllButton({ tracks }: { tracks: RemoteTrack[] }) {
  if (tracks.length === 0) return null;
  return (
    <Button size="sm" icon={<Play className="size-4 fill-current" />} onClick={() => playRemote(tracks, "now")}>
      Play all
    </Button>
  );
}

export function SongList({ songs }: { songs: ReturnType<typeof usePagedSongs> }) {
  const { data, loadMore, loading, canLoadMore } = songs;
  if (!data) return null;
  const tracks = songTracks(data);
  return (
    <>
      {data.pending && (
        <p className="mb-2 flex items-center gap-2 text-xs text-muted">
          <Loader2 className="size-3.5 animate-spin" />
          {data.songs.length ? "Refreshing…" : "Finding songs…"}
        </p>
      )}
      <div className="grid grid-cols-1 gap-x-4 lg:grid-cols-2">
        {data.songs.map((s, i) =>
          s.remote ? (
            <RemoteTrackRow
              key={`${s.remote.provider}:${s.remote.id}`}
              t={s.remote}
              index={i}
              list={tracks}
              recommended
              extra={
                s.reasons[0] ? (
                  <span className="hidden max-w-56 truncate text-xs text-faint xl:block" title={s.reasons.map((r) => r.label).join("\n")}>
                    {s.reasons[0].label}
                  </span>
                ) : undefined
              }
            />
          ) : null,
        )}
      </div>
      {canLoadMore && (
        <div className="mt-3">
          <Button size="sm" variant="ghost" loading={loading} onClick={() => void loadMore()}>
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
