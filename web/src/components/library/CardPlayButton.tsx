import { useState } from "react";
import { Play } from "lucide-react";
import { cn } from "@/lib/utils";
import { Spinner } from "@/components/ui/Button";

/**
 * The round play button that rises into the bottom-right corner of a card's artwork on hover.
 * Put it next to (not inside) the artwork's link, in a `relative` box around the artwork.
 */
export function CardPlayButton({ label, onPlay, round = false }: { label: string; onPlay: () => unknown; /** Over round artwork (artists): closer to the corner. */ round?: boolean }) {
  const [busy, setBusy] = useState(false);
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      disabled={busy}
      onClick={async (e) => {
        e.preventDefault();
        e.stopPropagation();
        setBusy(true);
        try {
          await onPlay();
        } finally {
          setBusy(false);
        }
      }}
      className={cn(
        "absolute flex size-11 items-center justify-center rounded-full bg-accent text-accent-fg shadow-xl transition hover:scale-105",
        round ? "right-1 bottom-1" : "right-2 bottom-2",
        busy ? "translate-y-0 opacity-100" : "translate-y-2 opacity-0 group-hover:translate-y-0 group-hover:opacity-100 focus-visible:translate-y-0 focus-visible:opacity-100",
      )}
    >
      {busy ? <Spinner className="size-5" /> : <Play className="ml-0.5 size-5 fill-current" />}
    </button>
  );
}
