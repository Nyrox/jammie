import { useEffect, useState } from "react";
import { liveQuery } from "dexie";

/** Dexie live query hook (re-runs when the underlying tables change). */
export function useLiveQuery<T>(fn: () => Promise<T>, deps: unknown[], enabled = true): T | undefined {
  const [value, setValue] = useState<T | undefined>(undefined);
  useEffect(() => {
    if (!enabled) return;
    const sub = liveQuery(fn).subscribe({ next: setValue, error: (e) => console.warn("liveQuery", e) });
    return () => sub.unsubscribe();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, ...deps]);
  return value;
}
