import { describe, expect, it } from "vitest";
import { bucketDays, localHours } from "./statsBuckets";

const NOW = Date.parse("2026-03-15T12:00:00Z");

describe("bucketDays", () => {
  it("fills a week with zeros", () => {
    const r = bucketDays([{ day: "2026-03-14", plays: 5, ms_played: 1000 }], "week", NOW);
    expect(r.unit).toBe("day");
    expect(r.buckets).toHaveLength(7);
    expect(r.buckets[5].plays).toBe(5);
    expect(r.buckets[6].plays).toBe(0);
  });
  it("buckets a year by week", () => {
    const r = bucketDays([{ day: "2025-06-02", plays: 3, ms_played: 0 }], "year", NOW);
    expect(r.unit).toBe("week");
    expect(r.buckets.reduce((s, b) => s + b.plays, 0)).toBe(3);
    expect(r.buckets.length).toBeGreaterThanOrEqual(52);
  });
  it("buckets long histories by month", () => {
    const r = bucketDays([{ day: "2020-01-10", plays: 1, ms_played: 0 }], "all", NOW);
    expect(r.unit).toBe("month");
    expect(r.buckets[0].key).toBe("2020-01");
  });
});

describe("localHours", () => {
  it("rotates by the timezone offset", () => {
    const utc = new Array(24).fill(0);
    utc[23] = 7;
    expect(localHours(utc, 120)[1]).toBe(7);
    expect(localHours(utc, -300)[18]).toBe(7);
  });
});
