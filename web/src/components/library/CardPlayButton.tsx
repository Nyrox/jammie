import { useState } from "react";
import { Play } from "lucide-react";
import { cn } from "@/lib/utils";
import { Spinner } from "@/components/ui/Button";

/**
 * The round play button that grows in over the center of a card's artwork on hover.
 * Put it next to (not inside) the artwork's link, in a `relative` box around the artwork.
 * Hidden, it lets clicks through to the link (phones never hover, so a tap opens the card).
 */
export function CardPlayButton({ label, onPlay }: { label: string; onPlay: () => unknown }) {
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
        "absolute inset-0 m-auto flex size-12 items-center justify-center rounded-full bg-accent text-accent-fg shadow-xl transition hover:brightness-110",
        busy
          ? "scale-100 opacity-100"
          : "pointer-events-none scale-75 opacity-0 group-hover:pointer-events-auto group-hover:scale-100 group-hover:opacity-100 focus-visible:pointer-events-auto focus-visible:scale-100 focus-visible:opacity-100",
      )}
    >
      {busy ? <Spinner className="size-5" /> : <Play className="ml-0.5 size-5 fill-current" />}
    </button>
  );
}
