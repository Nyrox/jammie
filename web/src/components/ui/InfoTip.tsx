import { Info } from "lucide-react";
import { cn } from "@/lib/utils";

/** An explanation that isn't obvious from the page: shown on hover or focus, not as text. */
export function InfoTip({ text, className }: { text: string; className?: string }) {
  return (
    <span
      role="img"
      tabIndex={0}
      title={text}
      aria-label={text}
      className={cn("inline-flex shrink-0 cursor-help align-middle text-faint outline-none hover:text-muted focus-visible:text-white", className)}
    >
      <Info className="size-3.5" />
    </span>
  );
}
