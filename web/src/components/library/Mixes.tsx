import { MoreHorizontal, Radio } from "lucide-react";
import type { MixSummary } from "@/api/types";
import { startRadio } from "@/lib/playback";
import { artUrl } from "@/api/urls";
import { hashColor } from "@/lib/color";
import { Cover } from "@/components/ui/Misc";
import { useMenus } from "@/components/menus/menus";
import { CardPlayButton } from "./CardPlayButton";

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
  const menus = useMenus();
  const color = mix.color ?? hashColor(mix.id);
  const play = () => startRadio(mix.request.seeds, mix.request, mix.title);
  return (
    <div className="group relative w-full min-w-0 self-start" onContextMenu={(e) => menus.mix(e, mix)}>
      <div className="relative">
        <button
          type="button"
          onClick={() => void play()}
          className="block w-full overflow-hidden rounded-lg text-left shadow-lg shadow-black/30"
          style={{ background: color }}
          aria-label={mix.title}
        >
          <span className="relative block">
            <Mosaic covers={mix.covers} alt="" seed={mix.id} className="w-full opacity-80 mix-blend-luminosity transition group-hover:opacity-60" />
            <span className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/10 to-transparent" />
            <span dir="auto" className="absolute right-3 bottom-3 left-3 line-clamp-2 text-lg leading-tight font-extrabold">
              {mix.title}
            </span>
            <Radio className="absolute top-2 left-2 size-4 text-white/80" />
          </span>
        </button>
        <CardPlayButton label={`Play ${mix.title}`} onPlay={play} />
      </div>
      <div className="mt-2 flex items-start gap-1">
        <div dir="auto" className="line-clamp-2 min-w-0 flex-1 text-xs text-muted">
          {mix.subtitle}
        </div>
        <button
          type="button"
          aria-label={`More actions for ${mix.title}`}
          title="More actions"
          onClick={(e) => menus.mix(e, mix)}
          className="mt-0.5 rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
        >
          <MoreHorizontal className="size-4" />
        </button>
      </div>
    </div>
  );
}
