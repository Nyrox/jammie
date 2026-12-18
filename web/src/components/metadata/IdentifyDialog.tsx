import { plural } from "@/lib/format";
import { useEffect, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, ChevronDown, ChevronRight, ExternalLink, Search } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import type { AlbumSummary, IdentifyRequest, MatchCandidate } from "@/api/types";
import { cn } from "@/lib/utils";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { TextInput } from "@/components/ui/Inputs";
import { Badge, Cover, Empty, ErrorState, Loading } from "@/components/ui/Misc";
const toast = toastFor("library");

function scoreColor(score: number): string {
  return score >= 0.9 ? "text-emerald-400" : score >= 0.75 ? "text-amber-300" : "text-red-400";
}

/** MusicBrainz identification: candidates with distance breakdown, manual search and apply. */
export function IdentifyDialog({ album, open, onClose }: { album: AlbumSummary; open: boolean; onClose: () => void }) {
  const qc = useQueryClient();
  const [artist, setArtist] = useState(album.artist_credit);
  const [title, setTitle] = useState(album.title);
  const [release, setRelease] = useState("");
  const search = useMutation({ mutationFn: (b: IdentifyRequest) => api.albums.identify(album.id, b) });
  const apply = useMutation({
    mutationFn: (releaseId: string) => api.albums.applyMatch(album.id, { release_id: releaseId }),
    onSuccess: (d) => {
      qc.setQueryData(qk.album(album.id), d);
      invalidateEntities(["album", "track", "artist", "genre"]);
      toast.success("Match applied");
      onClose();
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  useEffect(() => {
    if (open) search.mutate({});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, album.id]);

  const res = search.data;
  return (
    <Dialog open={open} onClose={onClose} size="xl" title="Identify album" description="Match against MusicBrainz releases. A lower distance is better; the score summarises all parts.">
      <form
        className="mb-4 grid grid-cols-1 gap-2 sm:grid-cols-[1fr_1fr_1fr_auto]"
        onSubmit={(e) => {
          e.preventDefault();
          search.mutate(release.trim() ? { release: release.trim() } : { artist, album: title });
        }}
      >
        <TextInput aria-label="Artist" placeholder="Artist" value={artist} onChange={(e) => setArtist(e.target.value)} />
        <TextInput aria-label="Album" placeholder="Album" value={title} onChange={(e) => setTitle(e.target.value)} />
        <TextInput
          aria-label="Release id or MusicBrainz URL"
          placeholder="Release id / MusicBrainz URL"
          value={release}
          onChange={(e) => setRelease(e.target.value)}
        />
        <Button type="submit" icon={<Search className="size-4" />} loading={search.isPending}>
          Search
        </Button>
      </form>
      {search.isPending && <Loading label="Searching MusicBrainz…" />}
      {search.isError && <ErrorState error={search.error} retry={() => search.mutate({})} />}
      {res && res.candidates.length === 0 && <Empty title="No candidates" />}
      {res && (
        <ul className="max-h-[60vh] space-y-2 overflow-y-auto pr-1">
          {res.candidates.map((c) => (
            <CandidateRow
              key={c.release_id}
              c={c}
              current={res.current_release_id === c.release_id}
              applying={apply.isPending && apply.variables === c.release_id}
              onApply={() => apply.mutate(c.release_id)}
            />
          ))}
        </ul>
      )}
    </Dialog>
  );
}

function CandidateRow({ c, current, applying, onApply }: { c: MatchCandidate; current: boolean; applying: boolean; onApply: () => void }) {
  const [open, setOpen] = useState(false);
  const mbUrl = c.provider === "musicbrainz" ? `https://musicbrainz.org/release/${c.release_id}` : null;
  return (
    <li className={cn("rounded-xl border p-3", current ? "border-accent/60 bg-accent-soft" : "border-line bg-surface")}>
      <div className="flex items-start gap-3">
        <Cover url={c.cover_url} alt={c.title} size={128} className="size-16 shrink-0" />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span dir="auto" className="truncate font-semibold">
              {c.title}
            </span>
            {c.disambiguation && <span className="text-xs text-muted">({c.disambiguation})</span>}
            {current && <Badge className="bg-accent text-accent-fg">current</Badge>}
          </div>
          <div dir="auto" className="truncate text-sm text-white/80">
            {c.artist}
          </div>
          <div className="mt-0.5 flex flex-wrap gap-x-3 text-xs text-muted">
            {c.date && <span>{c.date}</span>}
            {c.country && <span>{c.country}</span>}
            {c.label && <span dir="auto">{c.label}</span>}
            {c.catalog_number && <span>{c.catalog_number}</span>}
            {c.format && <span>{c.format}</span>}
            <span>{plural(c.track_count, "song")}</span>
          </div>
          <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1">
            {c.distance.map((d) => (
              <div key={d.name} className="flex items-center gap-1.5 text-[11px] text-muted" title={`distance ${d.value.toFixed(2)} × weight ${d.weight}`}>
                <span className="w-20 truncate">{d.name.replace(/_/g, " ")}</span>
                <span className="h-1.5 w-16 overflow-hidden rounded-full bg-white/10">
                  <span
                    className={cn("block h-full", d.value < 0.1 ? "bg-emerald-400" : d.value < 0.4 ? "bg-amber-300" : "bg-red-400")}
                    style={{ width: `${Math.max(4, (1 - d.value) * 100)}%` }}
                  />
                </span>
              </div>
            ))}
          </div>
        </div>
        <div className="flex shrink-0 flex-col items-end gap-2">
          <span className={cn("text-lg font-bold tabular-nums", scoreColor(c.score))}>{Math.round(c.score * 100)}%</span>
          <Button size="sm" variant={current ? "secondary" : "primary"} icon={<Check className="size-4" />} loading={applying} onClick={onApply}>
            {current ? "Re-apply" : "Apply"}
          </Button>
          {mbUrl && (
            <a href={mbUrl} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-1 text-xs text-muted hover:text-white">
              MusicBrainz <ExternalLink className="size-3" />
            </a>
          )}
        </div>
      </div>
      {c.mapping.length > 0 && (
        <div className="mt-2">
          <button type="button" className="inline-flex items-center gap-1 text-xs text-accent hover:underline" onClick={() => setOpen(!open)} aria-expanded={open}>
            {open ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />} Track mapping
          </button>
          {open && (
            <table className="mt-2 w-full text-xs">
              <thead className="text-left text-faint">
                <tr>
                  <th className="py-1 font-normal">Your song</th>
                  <th className="py-1 font-normal">Release song</th>
                  <th className="py-1 text-right font-normal">Distance</th>
                </tr>
              </thead>
              <tbody>
                {c.mapping.map((m) => (
                  <tr key={m.track_id} className="border-t border-line">
                    <td dir="auto" className="py-1 pr-2">
                      {m.track_title}
                    </td>
                    <td dir="auto" className={cn("py-1 pr-2", !m.matched_title && "text-red-400")}>
                      {m.matched_position ? `${m.matched_position}. ` : ""}
                      {m.matched_title ?? "unmatched"}
                    </td>
                    <td className={cn("py-1 text-right tabular-nums", m.distance > 0.3 ? "text-amber-300" : "text-muted")}>
                      {m.distance.toFixed(2)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </li>
  );
}
