import { useEffect, useRef, useState, type RefObject } from "react";

/**
 * Close a popover when the user clicks/taps outside it or presses Escape.
 * `ignore` is a CSS selector for elements that toggle the popover themselves (so a click on the
 * trigger doesn't close-then-reopen).
 */
export function useDismiss(ref: RefObject<HTMLElement | null>, open: boolean, onClose: () => void, ignore?: string): void {
  const cb = useRef(onClose);
  cb.current = onClose;
  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      const t = e.target as Element | null;
      if (!t || ref.current?.contains(t)) return;
      if (ignore && t.closest?.(ignore)) return;
      // Clicks inside the context menu or a dialog opened from the popover shouldn't close it.
      if (t.closest?.('[role="menu"],[role="dialog"]')) return;
      cb.current();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") cb.current();
    };
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, ref, ignore]);
}

const coarseQuery = typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(pointer: coarse)") : null;

/** Touch-first device: single tap plays (double-tap is not a thing on phones). */
export function isCoarsePointer(): boolean {
  return !!coarseQuery?.matches;
}

/**
 * True when a (double) click originated on a button, link or form control inside a row.
 * Elements marked `data-row-passthrough` (song title links) count as part of the row.
 */
export function fromInteractive(e: React.MouseEvent): boolean {
  const t = e.target as Element | null;
  const hit = t?.closest?.('button:not([data-row-passthrough]), a:not([data-row-passthrough]), input, select, textarea, label, [role="button"], [role="slider"]');
  return !!hit && hit !== e.currentTarget && (e.currentTarget as Element).contains(hit);
}

/** Whether a CSS media query matches, updated when it changes. */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => typeof window !== "undefined" && window.matchMedia(query).matches);
  useEffect(() => {
    const m = window.matchMedia(query);
    const on = () => setMatches(m.matches);
    on();
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, [query]);
  return matches;
}
