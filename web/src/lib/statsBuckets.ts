// Turn sparse per-day stats into evenly spaced buckets for charts.
import type { DayStat, StatsRange } from "@/api/types";

export interface Bucket {
  key: string;
  label: string;
  title: string;
  plays: number;
  ms: number;
}

const DAY = 86_400_000;
const RANGE_DAYS: Record<Exclude<StatsRange, "all">, number> = { week: 7, month: 30, quarter: 91, year: 365 };

function utcDay(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}
function parseDay(s: string): number {
  return Date.parse(`${s}T00:00:00Z`);
}

/** Fill missing days with zeros, then bucket by day / week / month depending on the span. */
export function bucketDays(days: DayStat[], range: StatsRange, now = Date.now()): { unit: "day" | "week" | "month"; buckets: Bucket[] } {
  const byDay = new Map(days.map((d) => [d.day, d]));
  const end = parseDay(utcDay(now));
  const first = days.length ? Math.min(...days.map((d) => parseDay(d.day))) : end;
  const start = range === "all" ? first : end - (RANGE_DAYS[range] - 1) * DAY;
  const span = Math.round((end - start) / DAY) + 1;
  const unit: "day" | "week" | "month" = span <= 120 ? "day" : span <= 730 ? "week" : "month";
  const map = new Map<string, Bucket>();
  const fmtDay = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone: "UTC" });
  const fmtMonth = new Intl.DateTimeFormat(undefined, { month: "short", year: "2-digit", timeZone: "UTC" });
  const fmtLong = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeZone: "UTC" });
  for (let t = start; t <= end; t += DAY) {
    const day = utcDay(t);
    const d = byDay.get(day);
    let key: string;
    let label: string;
    let title: string;
    if (unit === "day") {
      key = day;
      label = fmtDay.format(t);
      title = fmtLong.format(t);
    } else if (unit === "week") {
      const dow = (new Date(t).getUTCDay() + 6) % 7; // Monday = 0
      const ws = t - dow * DAY;
      key = utcDay(ws);
      label = fmtDay.format(ws);
      title = `Week of ${fmtLong.format(ws)}`;
    } else {
      key = day.slice(0, 7);
      label = fmtMonth.format(t);
      title = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric", timeZone: "UTC" }).format(t);
    }
    const b = map.get(key) ?? { key, label, title, plays: 0, ms: 0 };
    b.plays += d?.plays ?? 0;
    b.ms += d?.ms_played ?? 0;
    map.set(key, b);
  }
  return { unit, buckets: [...map.values()] };
}

/** Rotate 24 UTC-hour buckets into local hours (offset rounded to whole hours). */
export function localHours(byHourUtc: number[], offsetMinutes = -new Date().getTimezoneOffset()): number[] {
  const shift = Math.round(offsetMinutes / 60);
  const out = new Array<number>(24).fill(0);
  byHourUtc.forEach((v, h) => {
    out[(((h + shift) % 24) + 24) % 24] += v;
  });
  return out;
}
