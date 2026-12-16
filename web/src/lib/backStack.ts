// What the Android back button closes first: every open overlay (dialog, menu sheet, now
// playing, queue, devices…) registers here while open; back closes the most recent one, and
// only with none open does it navigate.
import { useEffect, useRef } from "react";

const stack: { close: () => void }[] = [];

/** While `open`, the back button calls `close` (the most recently opened overlay first). */
export function useBackClose(open: boolean, close: () => void): void {
  const fn = useRef(close);
  fn.current = close;
  useEffect(() => {
    if (!open) return;
    const entry = { close: () => fn.current() };
    stack.push(entry);
    return () => {
      const i = stack.lastIndexOf(entry);
      if (i >= 0) stack.splice(i, 1);
    };
  }, [open]);
}

/** Close the top overlay; false when nothing was open. */
export function closeTopOverlay(): boolean {
  const top = stack.pop();
  if (!top) return false;
  top.close();
  return true;
}
