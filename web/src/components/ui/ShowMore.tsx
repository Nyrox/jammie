import { useState, type ReactNode } from "react";
import { Button } from "./Button";

/**
 * A list shown `initial` items at first, all of them after "Show more" (and back with "Show
 * less"). Use it for every capped list so they all behave alike.
 */
export function useShowMore(count: number, initial: number): { limit: number | undefined; expanded: boolean; control: ReactNode } {
  const [expanded, setExpanded] = useState(false);
  const control =
    count > initial ? (
      <div className="mt-3">
        <Button size="sm" variant="ghost" onClick={() => setExpanded(!expanded)}>
          {expanded ? "Show less" : "Show more"}
        </Button>
      </div>
    ) : null;
  return { limit: expanded ? undefined : initial, expanded, control };
}
