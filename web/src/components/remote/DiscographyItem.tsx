import { plural } from "@/lib/format";
import { useState } from "react";
import { Link } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { Ban, Check, Download, ListChecks, Search } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { DiscographyEntry, DiscographySource } from "@/api/types";
import { albumTypeLabel, providerLabel } from "@/lib/format";
import { cn } from "@/lib/utils";
import { CONFIDENT } from "@/lib/albumSources";
import { ProviderBadge } from "@/components/library/Badges";
import { Button, IconButton } from "@/components/ui/Button";
import { Badge, Cover } from "@/components/ui/Misc";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { remoteAlbumPath } from "@/components/remote/RemoteItems";
import { DiscographySourcesDialog, acquireEntry, confidentSource, rankSources } from "@/components/remote/DiscographySources";
const toast = toastFor("downloads");

/**
 * One release of an artist's discography: open it, get it (when a source is confidently
 * matched), inspect or pick sources, dismiss it. `showArtist` names the artist (Discover).
 */
export function DiscographyItem({
  e,
  artistId,
  artistName,
  showArtist = false,
}: {
  e: DiscographyEntry;
  artistId: string;
  artistName: string;
  showArtist?: boolean;
}) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  // The source picker, opened on a given source (null = closed).
  const [inspect, setInspect] = useState<{ source?: DiscographySource } | null>(null);
  const get = async () => {
    setBusy(true);
    await acquireEntry(e);
    setBusy(false);
  };
  const dismiss = async () => {
    try {
      await api.artists.dismissEntry(artistId, e.id);
      void qc.invalidateQueries({ queryKey: qk.discography(artistId) });
      void qc.invalidateQueries({ queryKey: qk.missing });
    } catch (err) {
      toast.error(errorMessage(err));
    }
  };
  const lib = e.library_album;
  const best = rankSources(e.sources);
  const sure = confidentSource(e.sources);
  // Where the release opens: the library album, the confidently matched online album, or the
  // source picker when no match can be trusted blindly.
  const to = lib ? `/albums/${lib.id}` : sure ? remoteAlbumPath(sure) : null;
  const pick = () => setInspect({});
  const cover = lib ? (
    <Cover hash={lib.cover} alt={e.title} seed={e.id} size={128} className="size-16" />
  ) : (
    <Cover url={e.cover_url} alt={e.title} seed={e.id} size={128} className="size-16 grayscale-[40%] transition hover:grayscale-0" />
  );
  return (
    <div
      className={cn("flex items-center gap-3 rounded-xl border border-line p-2", lib ? "bg-surface" : "bg-transparent", e.dismissed && "opacity-50")}
      onContextMenu={
        !lib && !e.dismissed
          ? (ev) => openMenuAt(ev, [{ label: "Don't recommend this again", icon: <Ban className="size-4" />, onSelect: () => void dismiss() }], e.title)
          : undefined
      }
    >
      {to ? (
        <Link to={to} className="shrink-0" aria-label={`Open ${e.title}`}>
          {cover}
        </Link>
      ) : (
        <button type="button" className="shrink-0" aria-label={`Choose a source for ${e.title}`} onClick={pick}>
          {cover}
        </button>
      )}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1.5">
          {to ? (
            <Link to={to} dir="auto" className="truncate text-sm font-semibold hover:underline">
              {e.title}
            </Link>
          ) : (
            <button type="button" dir="auto" className="truncate text-left text-sm font-semibold hover:underline" onClick={pick}>
              {e.title}
            </button>
          )}
          {lib && <Check className="size-4 shrink-0 text-emerald-400" aria-label="In library" />}
        </div>
        {showArtist && (
          <Link to={`/artists/${artistId}`} dir="auto" className="block truncate text-xs text-white/80 hover:underline">
            {artistName}
          </Link>
        )}
        <div className="truncate text-xs text-muted">
          {[showArtist && e.album_type ? albumTypeLabel(e.album_type) : null, e.year ?? e.release_date, e.track_count ? plural(e.track_count, "song") : null, ...e.secondary_types].filter(Boolean).join(" · ")}
          {lib && lib.track_count < (e.track_count ?? 0) ? ` · have ${lib.track_count}` : ""}
        </div>
        {!lib && (
          <div className="mt-1 flex flex-wrap gap-1">
            {best.length === 0 && <span className="text-[11px] text-faint">No sources found</span>}
            {best.map((s) => (
              <button
                key={`${s.provider}:${s.id}`}
                type="button"
                title={`${s.title} — ${Math.round(s.confidence * 100)}% match. Click to inspect.`}
                aria-label={`Inspect ${providerLabel(s.provider)} source (${Math.round(s.confidence * 100)}% match)`}
                onClick={() => setInspect({ source: s })}
                className="inline-flex items-center gap-1 rounded px-0.5 transition hover:bg-white/10"
              >
                <ProviderBadge provider={s.provider} />
                <span className={cn("text-[10px]", s.confidence >= CONFIDENT ? "text-faint" : "text-amber-300/80")}>{Math.round(s.confidence * 100)}%</span>
              </button>
            ))}
          </div>
        )}
      </div>
      {!lib && (
        <div className="flex shrink-0 flex-col gap-1">
          {sure ? (
            <Button size="sm" variant="primary" icon={<Download className="size-3.5" />} loading={busy} onClick={() => void get()}>
              Download
            </Button>
          ) : (
            <Button
              size="sm"
              icon={best.length ? <ListChecks className="size-3.5" /> : <Search className="size-3.5" />}
              title={best.length ? "No confident match — inspect the sources first" : "Search for a source"}
              onClick={pick}
            >
              {best.length ? "Choose" : "Find"}
            </Button>
          )}
          {!e.dismissed && (
            <IconButton size="sm" label="Don't recommend this again" onClick={() => void dismiss()}>
              <Ban className="size-3.5" />
            </IconButton>
          )}
        </div>
      )}
      {e.mb_release_group_id && lib && <Badge title="MusicBrainz release group">MB</Badge>}
      {inspect && <DiscographySourcesDialog open onClose={() => setInspect(null)} entry={e} artist={artistName} initial={inspect.source} />}
    </div>
  );
}
