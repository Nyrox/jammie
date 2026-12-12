import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useScrollElement } from "@/components/layout/ScrollContext";

/** Virtualised responsive card grid with infinite loading. */
export function VirtualGrid<T>({
  items,
  render,
  minWidth = 160,
  gap = 16,
  extraHeight = 52,
  onEndReached,
  getKey,
}: {
  items: T[];
  render: (item: T) => ReactNode;
  minWidth?: number;
  gap?: number;
  /** Text below the square artwork. */
  extraHeight?: number;
  onEndReached?: () => void;
  getKey: (item: T) => string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const getScroll = useScrollElement();

  useLayoutEffect(() => {
    if (!ref.current) return;
    const ro = new ResizeObserver((es) => setWidth(es[0].contentRect.width));
    ro.observe(ref.current);
    setWidth(ref.current.clientWidth);
    return () => ro.disconnect();
  }, []);

  const cols = Math.max(1, Math.floor((width + gap) / (minWidth + gap)));
  const cardW = width > 0 ? (width - gap * (cols - 1)) / cols : minWidth;
  const rowH = cardW + extraHeight + gap;
  const rows = Math.ceil(items.length / cols);

  const v = useVirtualizer({
    count: rows,
    getScrollElement: getScroll,
    estimateSize: () => rowH,
    overscan: 3,
    scrollMargin: ref.current?.offsetTop ?? 0,
  });
  useEffect(() => v.measure(), [rowH, v]);

  const vitems = v.getVirtualItems();
  const lastRow = vitems[vitems.length - 1]?.index ?? 0;
  useEffect(() => {
    if (onEndReached && rows > 0 && lastRow >= rows - 3) onEndReached();
  }, [lastRow, rows, onEndReached]);

  return (
    <div ref={ref} className="w-full">
      <div style={{ height: v.getTotalSize(), position: "relative" }}>
        {vitems.map((r) => (
          <div
            key={r.key}
            style={{
              position: "absolute",
              top: 0,
              left: 0,
              right: 0,
              transform: `translateY(${r.start - v.options.scrollMargin}px)`,
              display: "grid",
              gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))`,
              columnGap: gap,
            }}
          >
            {items.slice(r.index * cols, r.index * cols + cols).map((it) => (
              <div key={getKey(it)}>{render(it)}</div>
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}

/** Virtualised fixed-height row list against the page scroll container. */
export function VirtualList<T>({
  items,
  rowHeight,
  render,
  onEndReached,
  getKey,
}: {
  items: T[];
  rowHeight: number;
  render: (item: T, index: number) => ReactNode;
  onEndReached?: () => void;
  getKey: (item: T) => string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const getScroll = useScrollElement();
  const v = useVirtualizer({
    count: items.length,
    getScrollElement: getScroll,
    estimateSize: () => rowHeight,
    overscan: 10,
    scrollMargin: ref.current?.offsetTop ?? 0,
    getItemKey: (i) => getKey(items[i]),
  });
  const vitems = v.getVirtualItems();
  const last = vitems[vitems.length - 1]?.index ?? 0;
  useEffect(() => {
    if (onEndReached && items.length > 0 && last >= items.length - 15) onEndReached();
  }, [last, items.length, onEndReached]);
  return (
    <div ref={ref} className="w-full">
      <div style={{ height: v.getTotalSize(), position: "relative" }}>
        {vitems.map((r) => (
          <div
            key={r.key}
            style={{
              position: "absolute",
              top: 0,
              left: 0,
              right: 0,
              height: rowHeight,
              transform: `translateY(${r.start - v.options.scrollMargin}px)`,
            }}
          >
            {render(items[r.index], r.index)}
          </div>
        ))}
      </div>
    </div>
  );
}
