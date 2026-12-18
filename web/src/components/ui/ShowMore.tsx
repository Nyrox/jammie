import { useState, type ReactNode } from "react";
import { Button } from "./Button";

/**
 * A list shown `step` items at first, `step` more per "Show more"; the button goes away once
 * everything shows. Use it for every capped list so they all behave alike.
 */
export function useShowMore(count: number, step: number): { limit: number; control: ReactNode } {
  const [limit, setLimit] = useState(step);
  const control = count > limit ? <ShowMoreButton onClick={() => setLimit(limit + step)} /> : null;
  return { limit, control };
}

/** The "Show more" under a list that loads more as it grows (same look as {@link useShowMore}'s). */
export function ShowMoreButton({ onClick, loading = false }: { onClick: () => void; loading?: boolean }) {
  return (
    <div className="mt-3">
      <Button size="sm" variant="ghost" loading={loading} onClick={onClick}>
        Show more
      </Button>
    </div>
  );
}
