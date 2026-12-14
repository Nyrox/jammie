import { Play, Radio } from "lucide-react";
import type { MixSummary } from "@/api/types";
import { startRadio } from "@/lib/playback";
import { artUrl } from "@/api/urls";
import { hashColor } from "@/lib/color";
import { Cover } from "@/components/ui/Misc";

/** Four-cover mosaic (playlists, mixes). */
export function Mosaic({ covers, alt, seed, className }: { covers: string[]; alt: string; seed: string; className?: string }) {
  if (covers.length >= 4)
    return (
      <div className={`grid aspect-square grid-cols-2 overflow-hidden rounded-lg ${className ?? ""}`} role="img" aria-label={alt}>
        {covers.slice(0, 4).map((c, i) => (
          <img key={i} src={artUrl(c, 128) ?? undefined} alt="" loading="lazy" className="size-full object-cover" />
        ))}
      </div>
    );
  return <Cover hash={covers[0]} alt={alt} seed={seed} className={className} />;
}

export function MixCard({ mix }: { mix: MixSummary }) {
  const color = mix.color ?? hashColor(mix.id);
  return (
    <button
      type="button"
      onClick={() => void startRadio(mix.request.seeds, mix.request, mix.title)}
      className="group w-full min-w-0 self-start text-left"
      aria-label={`Play ${mix.title}`}
    >
      <div className="relative overflow-hidden rounded-lg shadow-lg shadow-black/30" style={{ background: color }}>
        <Mosaic covers={mix.covers} alt="" seed={mix.id} className="w-full opacity-80 mix-blend-luminosity transition group-hover:opacity-60" />
        <div className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/10 to-transparent" />
        <div className="absolute right-3 bottom-3 left-3">
          <div dir="auto" className="line-clamp-2 text-lg leading-tight font-extrabold">
            {mix.title}
          </div>
        </div>
        <span className="absolute top-2 right-2 flex size-10 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-xl transition group-hover:opacity-100 group-focus-visible:opacity-100">
          <Play className="ml-0.5 size-4 fill-current" />
        </span>
        <Radio className="absolute top-2 left-2 size-4 text-white/80" />
      </div>
      <div dir="auto" className="mt-2 line-clamp-2 text-xs text-muted">
        {mix.subtitle}
      </div>
    </button>
  );
}
