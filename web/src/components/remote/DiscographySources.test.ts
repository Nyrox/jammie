import { describe, expect, it } from "vitest";
import type { DiscographySource } from "@/api/types";
import { confidentSource, rankSources } from "./DiscographySources";

const s = (p: Partial<DiscographySource>): DiscographySource => ({
  provider: "youtube",
  id: Math.random().toString(36),
  url: "",
  title: "Album",
  confidence: 0.5,
  track_count: null,
  ...p,
});

describe("rankSources", () => {
  it("orders by confidence, then provider preference", () => {
    const yt = s({ provider: "youtube", confidence: 0.9 });
    const bc = s({ provider: "bandcamp", confidence: 0.9 });
    const sc = s({ provider: "soundcloud", confidence: 0.95 });
    expect(rankSources([yt, bc, sc])).toEqual([sc, bc, yt]);
  });
});

describe("confidentSource", () => {
  it("is the best source when it is a confident match", () => {
    const best = s({ confidence: 0.8 });
    expect(confidentSource([s({ confidence: 0.4 }), best])).toBe(best);
  });

  it("is null when every match is uncertain, or there are none", () => {
    expect(confidentSource([s({ confidence: 0.6 }), s({ confidence: 0.5 })])).toBeNull();
    expect(confidentSource([])).toBeNull();
  });
});
