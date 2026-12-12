import type { Reason, RadioExplain, RadioWeights } from "@/api/types";
import { Chip } from "@/components/ui/Misc";
import { cn } from "@/lib/utils";

export const FEATURE_LABELS: Record<keyof RadioWeights, { label: string; help: string }> = {
  genre: { label: "Genre match", help: "Similarity of the track's genres to the seeds' genre profile" },
  same_artist: { label: "Same artist", help: "Track is by one of the seed artists" },
  similar_artist: { label: "Similar artist", help: "Artist is similar to a seed artist (Last.fm, MusicBrainz, co-listening)" },
  co_listen: { label: "Co-listening", help: "You played it in the same sessions as the seeds" },
  tags: { label: "Shared tags", help: "Shares your tags with the seeds" },
  rating: { label: "Your rating", help: "How you rated / loved it" },
  popularity: { label: "Play count", help: "How often you play it" },
  freshness: { label: "Freshness", help: "Not played recently" },
  era: { label: "Era", help: "Release year close to the seeds" },
  novelty: { label: "Novelty", help: "Rarely played or recently added" },
};

const COLORS = [
  "bg-violet-400",
  "bg-sky-400",
  "bg-emerald-400",
  "bg-amber-400",
  "bg-pink-400",
  "bg-cyan-400",
  "bg-lime-400",
  "bg-orange-400",
  "bg-fuchsia-400",
  "bg-teal-400",
];

export function featureColor(feature: string): string {
  const keys = Object.keys(FEATURE_LABELS);
  const i = keys.indexOf(feature);
  return COLORS[(i >= 0 ? i : feature.length) % COLORS.length];
}

/** Score breakdown: one bar per feature, proportional to its contribution. */
export function ReasonList({ reasons, compact }: { reasons: Reason[]; compact?: boolean }) {
  const sorted = [...reasons].sort((a, b) => Math.abs(b.contribution) - Math.abs(a.contribution));
  const max = Math.max(0.0001, ...sorted.map((r) => Math.abs(r.contribution)));
  return (
    <ul className={cn("space-y-1.5", compact && "space-y-1")}>
      {sorted.map((r, i) => (
        <li key={`${r.feature}-${i}`} className="text-xs">
          <div className="flex items-center gap-2">
            <span className={cn("size-2 shrink-0 rounded-full", featureColor(r.feature))} />
            <span className="w-28 shrink-0 truncate text-muted" title={FEATURE_LABELS[r.feature as keyof RadioWeights]?.help}>
              {FEATURE_LABELS[r.feature as keyof RadioWeights]?.label ?? r.feature}
            </span>
            <div className="h-1.5 min-w-8 flex-1 overflow-hidden rounded-full bg-white/8">
              <div
                className={cn("h-full rounded-full", r.contribution < 0 ? "bg-red-400" : featureColor(r.feature))}
                style={{ width: `${(Math.abs(r.contribution) / max) * 100}%` }}
              />
            </div>
            <span className="w-12 shrink-0 text-right font-mono text-white/80">
              {r.contribution >= 0 ? "+" : ""}
              {r.contribution.toFixed(3)}
            </span>
          </div>
          {!compact && (
            <div dir="auto" className="mt-0.5 pl-4 text-white/70">
              {r.label}
              <span className="ml-1 text-faint">(value {r.value.toFixed(2)})</span>
            </div>
          )}
        </li>
      ))}
      {sorted.length === 0 && <li className="text-xs text-muted">No contributing features</li>}
    </ul>
  );
}

/** Stacked bar of contributions — compact visual for list rows. */
export function ScoreBar({ reasons, max }: { reasons: Reason[]; max: number }) {
  const pos = reasons.filter((r) => r.contribution > 0);
  return (
    <div className="flex h-1.5 w-full overflow-hidden rounded-full bg-white/8" aria-hidden>
      {pos.map((r, i) => (
        <div key={i} className={featureColor(r.feature)} style={{ width: `${(r.contribution / Math.max(max, 0.0001)) * 100}%` }} />
      ))}
    </div>
  );
}

/** Seed profile + weights + filtering stats ("how the engine understood your seeds"). */
export function ExplainPanel({ explain }: { explain: RadioExplain }) {
  const p = explain.profile;
  return (
    <div className="space-y-4 text-sm">
      {p.labels.length > 0 && (
        <div>
          <h4 className="mb-1 text-xs font-semibold tracking-wide text-muted uppercase">Seeds</h4>
          <div className="flex flex-wrap gap-1.5">
            {p.labels.map((l) => (
              <Chip key={l}>{l}</Chip>
            ))}
          </div>
        </div>
      )}
      {p.genres.length > 0 && (
        <div>
          <h4 className="mb-1 text-xs font-semibold tracking-wide text-muted uppercase">Genre profile</h4>
          <ul className="space-y-1">
            {p.genres.slice(0, 10).map((g) => (
              <li key={g.id} className="flex items-center gap-2 text-xs">
                <span dir="auto" className="w-32 truncate">
                  {g.name}
                </span>
                <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-white/8">
                  <div className="h-full bg-accent" style={{ width: `${Math.min(1, g.weight) * 100}%` }} />
                </div>
                <span className="w-10 text-right font-mono text-muted">{g.weight.toFixed(2)}</span>
                <span className="hidden w-28 truncate text-faint sm:block">{g.sources.join(", ")}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
      {p.artists.length > 0 && (
        <div>
          <h4 className="mb-1 text-xs font-semibold tracking-wide text-muted uppercase">Artists considered</h4>
          <ul className="grid gap-1 sm:grid-cols-2">
            {p.artists.slice(0, 16).map((a, i) => (
              <li key={i} className="flex items-center gap-2 text-xs">
                <span dir="auto" className="min-w-0 flex-1 truncate">
                  {a.artist.name}
                </span>
                <span className="font-mono text-muted">{a.weight.toFixed(2)}</span>
                <span className="w-32 truncate text-faint" title={a.why}>
                  {a.why}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="flex flex-wrap gap-x-6 gap-y-1 text-xs text-muted">
        {p.era && (
          <span>
            Era: {p.era.from}–{p.era.to}
          </span>
        )}
        {p.tags.length > 0 && <span>Tags: {p.tags.map((t) => t.name).join(", ")}</span>}
        <span>Candidates: {explain.candidates}</span>
        {explain.filtered.map((f) => (
          <span key={f.reason}>
            Filtered ({f.reason}): {f.count}
          </span>
        ))}
        <span>{explain.took_ms} ms</span>
      </div>
    </div>
  );
}
