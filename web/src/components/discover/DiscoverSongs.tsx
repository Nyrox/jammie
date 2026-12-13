import { useQuery } from "@tanstack/react-query";
import { Loader2, Play } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { RemoteTrack } from "@/api/types";
import { playRemote } from "@/lib/playback";
import { Button } from "@/components/ui/Button";
import { Section } from "@/components/ui/Misc";
import { RemoteTrackRow } from "@/components/remote/RemoteItems";

/**
 * A Discover song list made on the server (it takes a while the first time): the previous
 * list shows while a fresh one is made, and the page looks again until it's there.
 */
export function DiscoverSongsSection({ list, title, subtitle }: { list: "missing" | "new"; title: string; subtitle: string }) {
  const q = useQuery({
    queryKey: qk.discoverSongs(list),
    queryFn: list === "missing" ? api.recommendations.missingSongs : api.recommendations.newSongs,
    staleTime: 5 * 60_000,
    refetchInterval: (query) => (query.state.data?.pending ? 8_000 : false),
  });
  const songs = q.data?.songs ?? [];
  const tracks: RemoteTrack[] = songs.flatMap((s) => (s.remote ? [s.remote] : []));
  if (!q.data || (songs.length === 0 && !q.data.pending)) return null;
  return (
    <Section
      title={title}
      subtitle={subtitle}
      action={
        tracks.length > 0 ? (
          <Button size="sm" icon={<Play className="size-4 fill-current" />} onClick={() => playRemote(tracks, "now")}>
            Play all
          </Button>
        ) : undefined
      }
    >
      {q.data.pending && (
        <p className="mb-2 flex items-center gap-2 text-xs text-muted">
          <Loader2 className="size-3.5 animate-spin" />
          {songs.length ? "Refreshing these…" : "Finding songs (this takes a minute the first time)…"}
        </p>
      )}
      <div className="grid grid-cols-1 gap-x-4 lg:grid-cols-2">
        {songs.map((s, i) =>
          s.remote ? (
            <RemoteTrackRow
              key={`${s.remote.provider}:${s.remote.id}`}
              t={s.remote}
              index={i}
              list={tracks}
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
    </Section>
  );
}
