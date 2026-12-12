import { describe, expect, it } from "vitest";
import { isCompleted, isSkipped } from "./reporter";

describe("play rules", () => {
  it("counts ≥50% or ≥4min as completed", () => {
    expect(isCompleted(100_000, 200_000)).toBe(true);
    expect(isCompleted(99_000, 200_000)).toBe(false);
    expect(isCompleted(240_000, 900_000)).toBe(true);
    expect(isCompleted(10_000, null)).toBe(false);
  });
  it("skips are early and not natural ends", () => {
    expect(isSkipped(10_000, 200_000, false)).toBe(true);
    expect(isSkipped(40_000, 200_000, false)).toBe(false);
    expect(isSkipped(10_000, 15_000, true)).toBe(false);
    expect(isSkipped(10_000, 15_000, false)).toBe(false);
  });
});
