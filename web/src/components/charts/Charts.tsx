import { Empty } from "@/components/ui/Misc";
// Small, dependency-free SVG charts. Single-series forms only (one validated hue on the app
// surface), thin marks, hairline grid, per-mark hover/focus tooltips and a table view.
import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { Table2, BarChart3 } from "lucide-react";
import { cn } from "@/lib/utils";

/** Series hue validated against the surface (#13121a): L/chroma band + ≥3:1 contrast. */
export const SERIES = "#338ced";
const GRID = "#2c2a38";
const BASELINE = "#474747";
const INK_2 = "#9a97ab";

export interface Datum {
  key: string;
  /** Axis label (short). */
  label: string;
  /** Tooltip / table label (long). */
  title?: string;
  value: number;
}

function niceStep(max: number, ticks = 4): number {
  if (max <= 0) return 1;
  const raw = max / ticks;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const n = raw / mag;
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 5 ? 5 : 10) * mag;
}

const compact = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });
export function tickLabel(v: number, axisMax: number): string {
  return axisMax >= 10_000 ? compact.format(v) : v.toLocaleString();
}

function useWidth<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [w, setW] = useState(0);
  useLayoutEffect(() => {
    if (!ref.current) return;
    const ro = new ResizeObserver((es) => setW(es[0].contentRect.width));
    ro.observe(ref.current);
    setW(ref.current.clientWidth);
    return () => ro.disconnect();
  }, []);
  return [ref, w] as const;
}

/** Column path: 4px rounded data-end, square at the baseline. */
function columnPath(x: number, y: number, w: number, h: number): string {
  const r = Math.min(4, w / 2, h);
  if (h <= 0) return "";
  return `M${x},${y + h} V${y + r} Q${x},${y} ${x + r},${y} H${x + w - r} Q${x + w},${y} ${x + w},${y + r} V${y + h} Z`;
}

export function ChartCard({
  title,
  subtitle,
  children,
  table,
  className,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  children: ReactNode;
  /** Accessible table view of the same data. */
  table?: ReactNode;
  className?: string;
}) {
  const [asTable, setAsTable] = useState(false);
  return (
    <section className={cn("rounded-2xl border border-line bg-surface p-4", className)}>
      <div className="mb-3 flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <h2 className="text-sm font-semibold">{title}</h2>
          {subtitle && <p className="text-xs text-muted">{subtitle}</p>}
        </div>
        {table && (
          <button
            type="button"
            onClick={() => setAsTable(!asTable)}
            className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted hover:bg-white/8 hover:text-white"
            aria-pressed={asTable}
          >
            {asTable ? <BarChart3 className="size-3.5" /> : <Table2 className="size-3.5" />}
            {asTable ? "Chart" : "Table"}
          </button>
        )}
      </div>
      {asTable ? <div className="max-h-80 overflow-y-auto">{table}</div> : children}
    </section>
  );
}

export function DataTable({ rows, valueLabel, format }: { rows: Datum[]; valueLabel: string; format: (v: number) => string }) {
  return (
    <table className="w-full text-sm">
      <thead className="text-left text-xs text-muted">
        <tr>
          <th className="py-1 font-medium">Period</th>
          <th className="py-1 text-right font-medium">{valueLabel}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => (
          <tr key={r.key} className="border-t border-line">
            <td className="py-1">{r.title ?? r.label}</td>
            <td className="py-1 text-right tabular-nums">{format(r.value)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/**
 * Column chart for one series over ordered buckets (days, hours). Hover/focus a column for its
 * value; arrow keys move between columns when the chart has focus.
 */
export function ColumnChart({
  data,
  height = 180,
  format,
  ariaLabel,
  labelEvery,
  highlightMax = true,
}: {
  data: Datum[];
  height?: number;
  format: (v: number) => string;
  ariaLabel: string;
  /** Show every n-th x label (auto when omitted). */
  labelEvery?: number;
  /** Direct-label the tallest column. */
  highlightMax?: boolean;
}) {
  const [ref, width] = useWidth<HTMLDivElement>();
  const [active, setActive] = useState<number | null>(null);
  const tipId = useId();
  const max = Math.max(0, ...data.map((d) => d.value));
  const step = niceStep(max);
  const axisMax = Math.max(step, Math.ceil(max / step) * step);
  const ticks: number[] = [];
  for (let v = 0; v <= axisMax + 1e-9; v += step) ticks.push(v);
  const left = 44;
  const bottom = 22;
  const top = 18;
  const plotW = Math.max(0, width - left - 4);
  const plotH = height - top - bottom;
  const slot = data.length ? plotW / data.length : 0;
  const barW = Math.max(1, Math.min(24, slot - 2));
  const y = (v: number) => top + plotH - (v / axisMax) * plotH;
  const every = labelEvery ?? Math.max(1, Math.ceil(data.length / Math.max(1, Math.floor(plotW / 48))));
  const maxIdx = highlightMax && max > 0 ? data.findIndex((d) => d.value === max) : -1;
  const a = active !== null ? data[active] : null;

  return (
    <div ref={ref} className="relative w-full select-none">
      {width > 0 && (
        <svg
          width={width}
          height={height}
          role="img"
          aria-label={ariaLabel}
          tabIndex={0}
          aria-describedby={a ? tipId : undefined}
          className="block outline-none focus-visible:rounded focus-visible:ring-2 focus-visible:ring-accent"
          onKeyDown={(e) => {
            if (!data.length) return;
            if (e.key === "ArrowRight") {
              e.preventDefault();
              setActive((i) => Math.min(data.length - 1, (i ?? -1) + 1));
            } else if (e.key === "ArrowLeft") {
              e.preventDefault();
              setActive((i) => Math.max(0, (i ?? data.length) - 1));
            } else if (e.key === "Escape") setActive(null);
          }}
          onBlur={() => setActive(null)}
          onPointerLeave={() => setActive(null)}
        >
          {ticks.map((t) => (
            <g key={t}>
              <line x1={left} x2={width - 4} y1={y(t)} y2={y(t)} stroke={t === 0 ? BASELINE : GRID} strokeWidth={1} shapeRendering="crispEdges" />
              <text x={left - 8} y={y(t)} dy="0.32em" textAnchor="end" fontSize={11} fill={INK_2} className="tabular-nums">
                {tickLabel(t, axisMax)}
              </text>
            </g>
          ))}
          {data.map((d, i) => {
            const x = left + i * slot + (slot - barW) / 2;
            const h = (d.value / axisMax) * plotH;
            return (
              <g key={d.key}>
                <path d={columnPath(x, y(d.value), barW, h)} fill={SERIES} opacity={active === null || active === i ? 1 : 0.55} />
                {/* Hit target: the whole slot, taller than the mark. */}
                <rect x={left + i * slot} y={top} width={slot} height={plotH} fill="transparent" onPointerEnter={() => setActive(i)} />
                {i % every === 0 && (
                  <text x={left + i * slot + slot / 2} y={height - 6} textAnchor="middle" fontSize={11} fill={INK_2}>
                    {d.label}
                  </text>
                )}
              </g>
            );
          })}
          {maxIdx >= 0 && active === null && (
            <text x={left + maxIdx * slot + slot / 2} y={y(max) - 5} textAnchor="middle" fontSize={11} fontWeight={600} fill="#ecebf3">
              {format(max)}
            </text>
          )}
          {active !== null && (
            <line
              x1={left + active * slot + slot / 2}
              x2={left + active * slot + slot / 2}
              y1={top}
              y2={top + plotH}
              stroke={INK_2}
              strokeOpacity={0.35}
              strokeWidth={1}
              pointerEvents="none"
            />
          )}
        </svg>
      )}
      {a && active !== null && (
        <div
          id={tipId}
          role="status"
          className="pointer-events-none absolute z-10 -translate-x-1/2 rounded-lg border border-line bg-surface-3 px-2.5 py-1.5 text-xs shadow-xl"
          style={{ left: Math.min(Math.max(60, left + active * slot + slot / 2), width - 60), top: 0 }}
        >
          <div className="text-sm font-semibold text-white">{format(a.value)}</div>
          <div className="text-muted">{a.title ?? a.label}</div>
        </div>
      )}
    </div>
  );
}

export interface BarItem {
  key: string;
  label: ReactNode;
  value: number;
  sub?: ReactNode;
  to?: string;
  image?: ReactNode;
}

/** Ranked horizontal bars (one hue), value at the tip in text ink. */
export function BarList({ items, format, empty = "No data" }: { items: BarItem[]; format: (v: number) => string; empty?: string }) {
  const max = Math.max(0, ...items.map((i) => i.value));
  if (!items.length) return <Empty compact title={empty} />;
  return (
    <ol className="space-y-1.5">
      {items.map((it, idx) => {
        const label = (
          <span dir="auto" className="block truncate text-sm">
            {it.label}
          </span>
        );
        return (
          <li key={it.key} className="flex items-center gap-3" title={`${typeof it.label === "string" ? it.label : ""} ${format(it.value)}`}>
            <span className="w-5 shrink-0 text-right text-xs text-faint tabular-nums">{idx + 1}</span>
            {it.image}
            <div className="min-w-0 flex-1">
              <div className="flex items-baseline gap-2">
                <div className="min-w-0 flex-1">
                  {it.to ? (
                    <Link to={it.to} className="hover:underline">
                      {label}
                    </Link>
                  ) : (
                    label
                  )}
                  {it.sub && <span className="block truncate text-xs text-muted">{it.sub}</span>}
                </div>
              </div>
              <div className="mt-1 flex items-center gap-2">
                <div className="h-2 flex-1">
                  <div className="h-2 rounded-r-[4px]" style={{ width: `${max ? (it.value / max) * 100 : 0}%`, background: SERIES, minWidth: it.value > 0 ? 2 : 0 }} />
                </div>
                <span className="w-14 shrink-0 text-right text-xs text-white/85 tabular-nums">{format(it.value)}</span>
              </div>
            </div>
          </li>
        );
      })}
    </ol>
  );
}

export function StatTile({ label, value, sub }: { label: string; value: string; sub?: ReactNode }) {
  return (
    <div className="rounded-2xl border border-line bg-surface p-4">
      <div className="text-xs text-muted">{label}</div>
      <div className="mt-1 text-2xl font-semibold">{value}</div>
      {sub && <div className="mt-0.5 text-xs text-muted">{sub}</div>}
    </div>
  );
}
