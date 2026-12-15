import { useEffect, useMemo, useRef, useState } from "react";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";

/**
 * Desktop-style selection for song rows: click selects one, Ctrl/Cmd toggles, Shift extends
 * from the anchor; Ctrl+A, arrows/Home/End (Shift extends), Enter plays, Escape clears.
 * On touch a tap plays instead.
 */
export function useRowSelection<T>(
  items: T[],
  key: (t: T) => string,
  { play, reveal }: { play: (index: number) => void; reveal?: (index: number) => void },
) {
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const anchor = useRef<number | null>(null);
  const coarse = useMemo(isCoarsePointer, []);

  const onRowClick = (e: React.MouseEvent, i: number) => {
    if (fromInteractive(e)) return; // the row's own buttons and links
    if (coarse && !e.shiftKey && !e.metaKey && !e.ctrlKey) {
      play(i);
      return;
    }
    const id = key(items[i]);
    const next = new Set(selected);
    if (e.shiftKey && anchor.current !== null) {
      const [a, b] = [Math.min(anchor.current, i), Math.max(anchor.current, i)];
      for (let k = a; k <= b; k++) next.add(key(items[k]));
    } else if (e.metaKey || e.ctrlKey) {
      if (next.has(id)) next.delete(id);
      else next.add(id);
      anchor.current = i;
    } else {
      next.clear();
      next.add(id);
      anchor.current = i;
    }
    setSelected(next);
  };

  /** The rows a menu opened on row `i` applies to: the selection if `i` is in it, else just `i`. */
  const menuTargets = (i: number): T[] => {
    const id = key(items[i]);
    if (selected.has(id)) return items.filter((x) => selected.has(key(x)));
    setSelected(new Set([id]));
    anchor.current = i;
    return [items[i]];
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.target !== e.currentTarget) return; // keys on buttons/links inside rows
    if ((e.key === "a" || e.key === "A") && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      setSelected(new Set(items.map(key)));
      return;
    }
    if (items.length && (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Home" || e.key === "End")) {
      // Move the selection like a desktop list; Shift extends it from the anchor.
      e.preventDefault();
      const cur = anchor.current ?? -1;
      const last = items.length - 1;
      const next =
        e.key === "Home" ? 0 : e.key === "End" ? last : e.key === "ArrowDown" ? Math.min(last, cur + 1) : Math.max(0, cur < 0 ? 0 : cur - 1);
      if (e.shiftKey && anchor.current !== null) {
        const n = new Set(selected);
        n.add(key(items[next]));
        setSelected(n);
      } else setSelected(new Set([key(items[next])]));
      anchor.current = next;
      reveal?.(next);
      return;
    }
    if (selected.size === 0) return;
    const idx = items.findIndex((t) => selected.has(key(t)));
    if (e.key === "Enter" && idx >= 0) {
      e.preventDefault();
      const a = anchor.current;
      play(a !== null && items[a] !== undefined && selected.has(key(items[a])) ? a : idx);
    } else if (e.key === "Escape") setSelected(new Set());
  };

  // Drop selected rows that left the list.
  useEffect(() => {
    setSelected((s) => (s.size ? new Set([...s].filter((id) => items.some((t) => key(t) === id))) : s));
  }, [items]);

  return {
    selected,
    setSelected,
    anchor,
    onRowClick,
    onKeyDown,
    menuTargets,
    selectedItems: () => items.filter((t) => selected.has(key(t))),
  };
}
