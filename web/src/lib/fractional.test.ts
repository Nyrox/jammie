import { describe, expect, it } from "vitest";
import { compareKeys, isValidKey, keyBetween, keysBetween } from "./fractional";

describe("fractional index", () => {
  it("creates keys between bounds", () => {
    const a = keyBetween(null, null);
    const b = keyBetween(a, null);
    const c = keyBetween(null, a);
    expect(c < a && a < b).toBe(true);
    const m = keyBetween(a, b);
    expect(a < m && m < b).toBe(true);
  });

  it("never produces invalid keys over many inserts at the same spot", () => {
    let lo = keyBetween(null, null);
    const hi = keyBetween(lo, null);
    for (let i = 0; i < 200; i++) {
      const k = keyBetween(lo, hi);
      expect(isValidKey(k)).toBe(true);
      expect(lo < k && k < hi).toBe(true);
      lo = k;
    }
  });

  it("handles inserting before the first key repeatedly", () => {
    let hi = keyBetween(null, null);
    for (let i = 0; i < 100; i++) {
      const k = keyBetween(null, hi);
      expect(isValidKey(k)).toBe(true);
      expect(k < hi).toBe(true);
      hi = k;
    }
  });

  it("generates n sorted keys", () => {
    const keys = keysBetween("a", "b", 25);
    expect(keys).toHaveLength(25);
    const sorted = [...keys].sort(compareKeys);
    expect(sorted).toEqual(keys);
    expect(new Set(keys).size).toBe(25);
    expect(keys.every((k) => "a" < k && k < "b" && isValidKey(k))).toBe(true);
  });

  it("rejects inverted bounds", () => {
    expect(() => keyBetween("b", "a")).toThrow();
  });
});
