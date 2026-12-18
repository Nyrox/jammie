// Inspect the candidate sources of a discography release (tracklist, track count, year, a quick
// listen) and pick the one to download — instead of trusting a low-confidence best match.
import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, Download, ExternalLink, Search } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { DiscographyEntry, DiscographySource } from "@/api/types";
import { formatLongDuration, plural, providerLabel } from "@/lib/format";
import { CONFIDENT } from "@/lib/albumSources";
import { PROVIDER_RANK } from "@/lib/remoteGroup";
import { navigateTo } from "@/lib/nav";
import { cn } from "@/lib/utils";
import { ProviderBadge } from "@/components/library/Badges";
import { Dialog } from "@/components/ui/Dialog";
import { Button, LinkButton } from "@/components/ui/Button";
import { Cover, Empty, ErrorState, Loading } from "@/components/ui/Misc";
import { RemoteTrackRow, remoteAlbumPath } from "./RemoteItems";
import { Score } from "./ResolveDialogs";
const toast = toastFor("downloads");

type SourceKey = Pick<DiscographySource, "provider" | "id">;
const keyOf = (s: SourceKey) => `${s.provider}:${s.id}`;

/** Sources best first: confidence, then provider preference. */
export function rankSources(sources: DiscographySource[]): DiscographySource[] {
  return [...sources].sort((a, b) => b.confidence - a.confidence || PROVIDER_RANK[a.provider] - PROVIDER_RANK[b.provider]);
}

/** The source to trust without asking: the best one, if it is a confident match. */
export function confidentSource(sources: DiscographySource[]): DiscographySource | null {
  const best = rankSources(sources)[0];
  return best && best.confidence >= CONFIDENT ? best : null;
}

/** Queue a discography entry's download, from a given source or the best stored one. */
export async function acquireEntry(e: DiscographyEntry, src?: SourceKey): Promise<boolean> {
  try {
    await api.acquire.discography({ entry_id: e.id, ...(src ? { provider: src.provider, source_id: src.id } : {}) });
    toast.success(`Downloading “${e.title}”`, {
      description: src ? `From ${providerLabel(src.provider)} — follow progress in Activity.` : "Follow progress in Activity.",
      action: { label: "Activity", onClick: () => navigateTo("/activity") },
    });
    return true;
  } catch (err) {
    toast.error(errorMessage(err));
    return false;
  }
}

export function DiscographySourcesDialog({
  open,
  onClose,
  entry,
  artist,
  initial,
}: {
  open: boolean;
  onClose: () => void;
  entry: DiscographyEntry;
  artist: string;
  /** The source to show first (defaults to the best one). */
  initial?: SourceKey;
}) {
  // With nothing stored there is nothing to inspect, so search straight away.
  const [searched, setSearched] = useState(entry.sources.length === 0);
  const search = useQuery({
    queryKey: ["resolve-album", entry.title, artist, entry.year ?? null, entry.track_count ?? null],
    queryFn: () =>
      api.remote.resolveAlbum({
        title: entry.title,
        artist,
        ...(entry.year ? { year: entry.year } : {}),
        ...(entry.track_count ? { track_count: entry.track_count } : {}),
      }),
    enabled: open && searched,
    staleTime: 10 * 60_000,
  });
  const candidates = useMemo(() => {
    const stored = new Set(entry.sources.map(keyOf));
    const found: DiscographySource[] = (search.data ?? [])
      .filter((r) => !stored.has(keyOf(r.album)))
      .map((r) => ({ provider: r.album.provider, id: r.album.id, url: r.album.url, title: r.album.title, confidence: r.score, track_count: r.album.track_count }));
    return rankSources([...entry.sources, ...found]);
  }, [entry.sources, search.data]);

  const initialKey = initial ? keyOf(initial) : null;
  const [picked, setPicked] = useState(initialKey);
  useEffect(() => {
    if (open) setPicked(initialKey);
  }, [open, initialKey]);
  const selected = candidates.find((c) => keyOf(c) === picked) ?? candidates[0] ?? null;

  const expected = [entry.year ?? entry.release_date, entry.track_count ? plural(entry.track_count, "song") : null].filter(Boolean).join(" · ");
  return (
    <Dialog
      open={open}
      onClose={onClose}
      size="xl"
      title={`Sources for “${entry.title}”`}
      description={`${artist}${expected ? ` · ${expected}` : ""} — check a source before downloading it.`}
    >
      <div className="grid gap-4 md:grid-cols-[15rem_1fr]">
        <div className="flex min-w-0 flex-col gap-2">
          <ul className="max-h-48 space-y-1 overflow-y-auto md:max-h-[60vh]" aria-label="Sources">
            {candidates.map((c) => {
              const k = keyOf(c);
              const active = selected && keyOf(selected) === k;
              const countOff = entry.track_count != null && c.track_count != null && c.track_count !== entry.track_count;
              return (
                <li key={k}>
                  <button
                    type="button"
                    aria-pressed={!!active}
                    onClick={() => setPicked(k)}
                    className={cn("flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left transition hover:bg-white/8", active && "bg-white/10")}
                  >
                    <ProviderBadge provider={c.provider} />
                    <span className="min-w-0 flex-1">
                      <span dir="auto" className="block truncate text-sm">
                        {c.title}
                      </span>
                      <span className={cn("block text-[11px]", countOff ? "text-amber-300" : "text-faint")}>
                        {c.track_count != null ? plural(c.track_count, "song") : "? songs"}
                      </span>
                    </span>
                    <Score score={c.confidence} />
                  </button>
                </li>
              );
            })}
          </ul>
          {searched && search.isPending && <Loading label="Searching…" className="py-2" />}
          {searched && search.isError && <ErrorState error={search.error} retry={() => void search.refetch()} />}
          {searched && search.data && candidates.length === entry.sources.length && <p className="px-2 text-xs text-faint">No other matches found.</p>}
          {!searched && (
            <Button size="sm" variant="ghost" icon={<Search className="size-4" />} onClick={() => setSearched(true)}>
              Search for more
            </Button>
          )}
        </div>
        <div className="min-w-0">
          {selected ? (
            <SourcePreview key={keyOf(selected)} src={selected} entry={entry} onDone={onClose} />
          ) : (
            !search.isPending && <Empty title="No sources found" />
          )}
        </div>
      </div>
    </Dialog>
  );
}

function SourcePreview({ src, entry, onDone }: { src: DiscographySource; entry: DiscographyEntry; onDone: () => void }) {
  const navigate = useNavigate();
  const [busy, setBusy] = useState(false);
  const q = useQuery({ queryKey: qk.remoteAlbum(src.provider, src.id), queryFn: () => api.remote.album(src.provider, src.id), staleTime: 10 * 60_000 });
  const a = q.data;
  const tracks = a?.tracks ?? [];
  const count = tracks.length || a?.track_count || src.track_count;
  const total = tracks.reduce((sum, t) => sum + (t.duration_ms ?? 0), 0);
  const warnings = [
    entry.track_count != null && count != null && count !== entry.track_count ? `${plural(count, "song")}, expected ${entry.track_count}` : null,
    entry.year != null && a?.year != null && a.year !== entry.year ? `Released ${a.year}, expected ${entry.year}` : null,
    src.confidence < CONFIDENT ? "Low-confidence match" : null,
  ].filter((w): w is string => !!w);
  const download = async () => {
    setBusy(true);
    const ok = await acquireEntry(entry, src);
    setBusy(false);
    if (ok) onDone();
  };
  return (
    <div>
      <div className="mb-3 flex gap-4">
        <Cover url={a?.artwork_url} alt={src.title} seed={src.id} size={256} className="size-24 shrink-0 sm:size-28" />
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex items-center gap-2">
            <ProviderBadge provider={src.provider} />
            <Score score={src.confidence} />
          </div>
          <div dir="auto" className="truncate text-lg font-bold" title={a?.title ?? src.title}>
            {a?.title ?? src.title}
          </div>
          <div className="truncate text-sm text-muted">
            {a && <span dir="auto">{a.artist}</span>}
            {a?.year ? ` · ${a.year}` : ""}
            {count != null ? ` · ${plural(count, "song")}` : ""}
            {total ? ` · ${formatLongDuration(total)}` : ""}
          </div>
          {warnings.length > 0 && (
            <ul className="mt-1 space-y-0.5 text-xs text-amber-300">
              {warnings.map((w) => (
                <li key={w} className="flex items-center gap-1">
                  <AlertTriangle className="size-3 shrink-0" /> {w}
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
      <div className="mb-3 flex flex-wrap gap-2">
        <Button size="sm" variant="primary" icon={<Download className="size-4" />} loading={busy} onClick={() => void download()}>
          Download this
        </Button>
        <Button
          size="sm"
          onClick={() => {
            onDone();
            navigate(remoteAlbumPath(src));
          }}
        >
          Open album
        </Button>
        <LinkButton href={src.url} size="sm" variant="ghost" icon={<ExternalLink className="size-4" />}>
          {providerLabel(src.provider)}
        </LinkButton>
      </div>
      {q.isPending && <Loading label="Loading tracklist…" />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {a && tracks.length === 0 && <p className="text-sm text-muted">No tracklist available from {providerLabel(src.provider)}.</p>}
      {tracks.length > 0 && (
        <div className="max-h-[45vh] overflow-y-auto">
          {tracks.map((t, i) => (
            <RemoteTrackRow key={`${t.provider}:${t.id}`} t={t} index={i} list={tracks} showCover={false} showAlbum={false} />
          ))}
        </div>
      )}
    </div>
  );
}
