import type { QualityBadge as QB } from "@/api/types";
import { formatBitrate, providerLabel } from "@/lib/format";
import { Badge } from "@/components/ui/Misc";
import { cn } from "@/lib/utils";

const tierStyle: Record<string, string> = {
  hi_res: "bg-amber-400/15 text-amber-300",
  lossless: "bg-emerald-400/15 text-emerald-300",
  high: "bg-sky-400/15 text-sky-300",
  standard: "bg-white/10 text-white/70",
  low: "bg-white/5 text-white/50",
  remote: "bg-fuchsia-400/15 text-fuchsia-300",
  none: "bg-red-400/10 text-red-300",
};

const tierLabel: Record<string, string> = {
  hi_res: "Hi-Res",
  lossless: "Lossless",
  high: "HQ",
  standard: "",
  low: "LQ",
  remote: "Stream",
  none: "Unavailable",
};

export function qualityTitle(q: QB): string {
  const parts = [q.codec?.toUpperCase(), formatBitrate(q.bitrate)];
  if (q.bit_depth && q.sample_rate) parts.push(`${q.bit_depth}-bit/${(q.sample_rate / 1000).toFixed(1)}kHz`);
  return parts.filter(Boolean).join(" · ");
}

export function QualityBadge({ q, compact }: { q: QB; compact?: boolean }) {
  const label = tierLabel[q.tier] || (compact ? "" : q.codec?.toUpperCase() ?? "");
  if (!label) return null;
  return (
    <Badge className={tierStyle[q.tier]} title={qualityTitle(q)}>
      {label}
    </Badge>
  );
}

const providerStyle: Record<string, string> = {
  youtube: "bg-red-500/15 text-red-300",
  soundcloud: "bg-orange-500/15 text-orange-300",
  bandcamp: "bg-cyan-500/15 text-cyan-300",
  spotify: "bg-green-500/15 text-green-300",
  jellyfin: "bg-violet-500/15 text-violet-300",
};

export function ProviderBadge({ provider, className }: { provider: string; className?: string }) {
  return (
    <Badge className={cn(providerStyle[provider] ?? "bg-white/10 text-white/70", className)} title={providerLabel(provider)}>
      {provider === "youtube" ? "YT" : provider === "soundcloud" ? "SC" : provider === "bandcamp" ? "BC" : provider === "spotify" ? "SP" : providerLabel(provider)}
    </Badge>
  );
}

/** Badges for non-file origins (a track existing on several sources is one item). */
export function ProviderBadges({ providers, max = 3 }: { providers: string[]; max?: number }) {
  const remote = providers.filter((p) => !["file", "upload", "folder", "jellyfin"].includes(p));
  if (remote.length === 0) return null;
  return (
    <span className="inline-flex gap-1">
      {remote.slice(0, max).map((p) => (
        <ProviderBadge key={p} provider={p} />
      ))}
    </span>
  );
}
