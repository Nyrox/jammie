import { plural } from "@/lib/format";
import { useQuery } from "@tanstack/react-query";
import { Download } from "lucide-react";
import { api } from "@/api/endpoints";
import type { RemoteProvider } from "@/api/types";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { Cover, Empty, ErrorState, Loading } from "@/components/ui/Misc";
import { ProviderBadge } from "@/components/library/Badges";
import { RemoteTrackRow, SourceLink } from "./RemoteItems";
import { acquire } from "./acquire";

export function Score({ score, reasons = [] }: { score: number; reasons?: string[] }) {
  return (
    <span
      title={reasons.join("\n")}
      className={score >= 0.85 ? "text-xs text-emerald-400 tabular-nums" : score >= 0.6 ? "text-xs text-amber-300 tabular-nums" : "text-xs text-red-400 tabular-nums"}
    >
      {Math.round(score * 100)}%
    </span>
  );
}

/** Find a song on YouTube/SoundCloud/Bandcamp (Spotify matches resolve to those). */
export function FindTrackDialog({
  open,
  onClose,
  title,
  artist,
  album,
  durationMs,
  targetAlbumId,
  providers,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  artist: string;
  album?: string;
  durationMs?: number | null;
  targetAlbumId?: string;
  providers?: RemoteProvider[];
}) {
  const q = useQuery({
    queryKey: ["resolve-track", title, artist, album, durationMs, providers],
    queryFn: () =>
      api.remote.resolveTrack({
        title,
        artist,
        ...(album ? { album } : {}),
        ...(durationMs ? { duration_ms: durationMs } : {}),
        ...(providers ? { providers } : {}),
      }),
    enabled: open,
    staleTime: 5 * 60_000,
  });
  return (
    <Dialog open={open} onClose={onClose} size="lg" title={`Find “${title}”`} description={`${artist}${album ? ` · ${album}` : ""} — matches are ranked by title, artist, and duration.`}>
      {q.isPending && <Loading label="Searching sources…" />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data?.length === 0 && <Empty title="No matches found" />}
      <div className="max-h-[60vh] overflow-y-auto">
        {q.data?.map((r) => (
          <RemoteTrackRow
            key={`${r.track.provider}:${r.track.id}`}
            t={r.track}
            targetAlbumId={targetAlbumId}
            extra={<Score score={r.score} reasons={r.reasons} />}
          />
        ))}
      </div>
    </Dialog>
  );
}

/** Find a whole album elsewhere (complete a partial album / replace low-quality rips). */
export function FindAlbumDialog({
  open,
  onClose,
  title,
  artist,
  year,
  trackCount,
  targetAlbumId,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  artist: string;
  year?: number | null;
  trackCount?: number;
  targetAlbumId?: string;
}) {
  const q = useQuery({
    queryKey: ["resolve-album", title, artist, year, trackCount],
    queryFn: () =>
      api.remote.resolveAlbum({ title, artist, ...(year ? { year } : {}), ...(trackCount ? { track_count: trackCount } : {}) }),
    enabled: open,
    staleTime: 5 * 60_000,
  });
  return (
    <Dialog open={open} onClose={onClose} size="lg" title={`Find “${title}” online`} description={artist}>
      {q.isPending && <Loading label="Searching sources…" />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data?.length === 0 && <Empty title="No matches found" />}
      <ul className="max-h-[60vh] space-y-1 overflow-y-auto">
        {q.data?.map((r) => (
          <li key={`${r.album.provider}:${r.album.id}`} className="flex items-center gap-3 rounded-lg px-2 py-2 hover:bg-white/5">
            <Cover url={r.album.artwork_url} alt={r.album.title} seed={r.album.id} size={64} className="size-12 shrink-0" rounded="rounded" />
            <div className="min-w-0 flex-1">
              <div dir="auto" className="truncate text-sm font-medium">
                {r.album.title}
              </div>
              <div dir="auto" className="truncate text-xs text-muted">
                {r.album.artist}
                {r.album.year ? ` · ${r.album.year}` : ""}
                {r.album.track_count ? ` · ${plural(r.album.track_count, "song")}` : ""}
              </div>
            </div>
            <ProviderBadge provider={r.album.provider} />
            <Score score={r.score} reasons={r.reasons} />
            <SourceLink url={r.album.url} />
            <Button
              size="sm"
              icon={<Download className="size-4" />}
              onClick={async () => {
                if (await acquire(r.album.provider, "album", r.album.id, r.album.title, targetAlbumId)) onClose();
              }}
            >
              Download
            </Button>
          </li>
        ))}
      </ul>
    </Dialog>
  );
}
