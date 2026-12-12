import { useState } from "react";
import { Link } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { CheckCircle2, ScanSearch, Wand2 } from "lucide-react";
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { AlbumSummary } from "@/api/types";
import { useOffline } from "@/stores/net";
import { Button } from "@/components/ui/Button";
import { Cover, Empty, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";
import { IdentifyDialog } from "@/components/metadata/IdentifyDialog";
import { ArtistLinks } from "@/components/library/ArtistLinks";

export function ReviewPage() {
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.review, queryFn: api.metadata.review, enabled: !offline });
  const [album, setAlbum] = useState<AlbumSummary | null>(null);
  if (offline) return <Empty title="Metadata review needs a connection" />;
  return (
    <div>
      <PageHeader
        title="Metadata review"
        subtitle="Albums the MusicBrainz matcher wasn't sure about. Pick the right release, search manually, or edit by hand."
        actions={
          <Button
            icon={<Wand2 className="size-4" />}
            onClick={async () => {
              try {
                await api.metadata.identifyAll();
                toast.success("Identifying every album awaiting review", { description: "Follow it in Activity." });
              } catch (e) {
                toast.error(errorMessage(e));
              }
            }}
          >
            Identify all again
          </Button>
        }
      />
      {q.isPending && <Loading />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data?.length === 0 && <Empty icon={<CheckCircle2 className="size-10 text-emerald-400" />} title="All caught up">Every album is matched or manually edited.</Empty>}
      <ul className="space-y-2">
        {q.data?.map((r) => (
          <li key={r.album.id} className="flex items-center gap-4 rounded-xl border border-line bg-surface p-3">
            <Link to={`/albums/${r.album.id}`} className="shrink-0">
              <Cover hash={r.album.cover} alt={r.album.title} seed={r.album.id} size={128} className="size-16" />
            </Link>
            <div className="min-w-0 flex-1">
              <Link to={`/albums/${r.album.id}`} dir="auto" className="block truncate font-semibold hover:underline">
                {r.album.title}
              </Link>
              <div className="truncate text-sm text-muted">
                <ArtistLinks artists={r.album.artists} fallback={r.album.artist_credit} />
                {r.album.year ? ` · ${r.album.year}` : ""} · {r.album.track_count} tracks
              </div>
              <div className="mt-0.5 text-xs text-amber-300">{r.reason}</div>
            </div>
            <div className="hidden text-right text-xs text-muted sm:block">
              {r.candidate_count} candidates
              {r.best_score !== null && <div>best {Math.round(r.best_score * 100)}%</div>}
            </div>
            <Button variant="primary" size="sm" icon={<ScanSearch className="size-4" />} onClick={() => setAlbum(r.album)}>
              Review
            </Button>
          </li>
        ))}
      </ul>
      {album && <IdentifyDialog album={album} open onClose={() => {
        setAlbum(null);
        void q.refetch();
      }} />}
    </div>
  );
}
