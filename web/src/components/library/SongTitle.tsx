import { useEffect, useState } from "react";
import { Link, useNavigate } from "react-router";
import { Heart } from "lucide-react";
import type { TrackSummary } from "@/api/types";
import { cn } from "@/lib/utils";
import { setLoved } from "@/offline/actions";
import { isCoarsePointer } from "@/components/ui/hooks";

/**
 * A library song's title, linking to its page. Inside a row it stays out of the row's way:
 * Ctrl/Shift-clicks select rows (where rows are selectable) and a tap on touch plays the row.
 * `button`: for rows that drag as a whole, where a link could be followed after a drag.
 */
export function SongTitleLink({ id, title, className, button = false }: { id: string; title: string; className?: string; button?: boolean }) {
  const navigate = useNavigate();
  const to = `/tracks/${id}`;
  const passThrough = (e: React.MouseEvent) => {
    const selectable = !!(e.currentTarget as Element).closest("[aria-selected]");
    return (selectable && (e.shiftKey || e.ctrlKey || e.metaKey)) || isCoarsePointer();
  };
  const cls = cn("min-w-0 truncate text-left hover:underline", className);
  if (button)
    return (
      <button
        type="button"
        dir="auto"
        data-row-passthrough
        onClick={(e) => {
          if (passThrough(e)) return;
          e.stopPropagation();
          navigate(to);
        }}
        className={cls}
      >
        {title}
      </button>
    );
  return (
    <Link
      to={to}
      dir="auto"
      draggable={false}
      data-row-passthrough
      onClick={(e) => {
        if (passThrough(e)) {
          e.preventDefault();
          return;
        }
        e.stopPropagation();
      }}
      className={cls}
    >
      {title}
    </Link>
  );
}

/** The heart in song rows: always shown when loved, on hover otherwise. */
export function RowLove({ t, selected }: { t: Pick<TrackSummary, "id" | "loved">; selected?: boolean }) {
  // Shown at once, also in lists that aren't refetched when a song's love changes (history).
  const [loved, setShown] = useState(t.loved);
  useEffect(() => setShown(t.loved), [t.loved]);
  return (
    <button
      type="button"
      aria-label={loved ? "Unlove" : "Love"}
      aria-pressed={loved}
      title={loved ? "Unlove" : "Love"}
      onClick={(e) => {
        e.stopPropagation();
        setShown(!loved);
        void setLoved("track", t.id, !loved);
      }}
      className={cn(
        "shrink-0 rounded p-0.5",
        loved
          ? "text-pink-500 hover:text-pink-400"
          : "text-white/40 opacity-0 group-hover:opacity-100 hover:text-white focus-visible:opacity-100",
        selected && "opacity-100",
      )}
    >
      <Heart className={cn("size-4", loved && "fill-current")} />
    </button>
  );
}
