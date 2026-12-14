// @vitest-environment node
import { describe, expect, it } from "vitest";
import { metaFromPath, PresetDeck, parseIndex, validatePreset, type PresetMeta } from "./presets";

const meta = (id: string, category = "A"): PresetMeta => ({ id, name: `Preset ${id}`, category, group: "" });
const presets = [meta("a1"), meta("a2"), meta("b1", "B"), meta("a3"), meta("b2", "B")];

/** Deterministic PRNG (mulberry32). */
function seeded(seed: number) {
  return () => {
    seed |= 0;
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

describe("PresetDeck", () => {
  it("steps forward and backward with wrap-around", () => {
    const d = new PresetDeck(presets);
    expect(d.current).toBeNull();
    expect(d.step(1)?.id).toBe("a1");
    expect(d.step(1)?.id).toBe("a2");
    expect(d.step(-1)?.id).toBe("a1");
    expect(d.step(-1)?.id).toBe("b2");
    expect(d.step(1)?.id).toBe("a1");
  });

  it("starts from the end when stepping back first", () => {
    expect(new PresetDeck(presets).step(-1)?.id).toBe("b2");
  });

  it("skips broken presets", () => {
    const d = new PresetDeck(presets);
    d.select("a1");
    d.markBroken("a2");
    d.markBroken("b1");
    expect(d.step(1)?.id).toBe("a3");
    expect(d.step(-1)?.id).toBe("a1");
    expect(d.size).toBe(3);
  });

  it("returns null when everything is broken", () => {
    const d = new PresetDeck([meta("x"), meta("y")]);
    d.markBroken("x");
    d.markBroken("y");
    expect(d.step(1)).toBeNull();
    expect(d.random()).toBeNull();
    expect(d.size).toBe(0);
  });

  it("random visits every preset before repeating and never repeats the current one", () => {
    const d = new PresetDeck(presets, seeded(7));
    const first = d.random()!.id;
    const seen = new Set([first]);
    let prev = first;
    for (let i = 0; i < presets.length - 1; i++) {
      const p = d.random()!;
      expect(p.id).not.toBe(prev);
      seen.add(p.id);
      prev = p.id;
    }
    expect(seen.size).toBe(presets.length);
    for (let i = 0; i < 50; i++) {
      const p = d.random()!;
      expect(p.id).not.toBe(prev);
      prev = p.id;
    }
  });

  it("random skips broken presets and falls back to the only usable one", () => {
    const d = new PresetDeck([meta("x"), meta("y"), meta("z")], seeded(1));
    d.markBroken("x");
    d.markBroken("z");
    expect(d.random()?.id).toBe("y");
    expect(d.random()?.id).toBe("y");
  });

  it("filters by category and keeps the current preset when possible", () => {
    const d = new PresetDeck(presets, seeded(3));
    d.select("b1");
    d.setCategory("B");
    expect(d.current?.id).toBe("b1");
    expect(d.step(1)?.id).toBe("b2");
    expect(d.step(1)?.id).toBe("b1");
    for (let i = 0; i < 10; i++) expect(d.random()?.category).toBe("B");
    d.setCategory("A");
    expect(d.current).toBeNull();
    expect(d.step(1)?.id).toBe("a1");
    d.setCategory(null);
    expect(d.current?.id).toBe("a1");
    expect(d.size).toBe(5);
  });

  it("ignores unknown categories and ids", () => {
    const d = new PresetDeck(presets);
    d.setCategory("Nope");
    expect(d.category).toBeNull();
    expect(d.select("missing")).toBeNull();
    expect(d.categories()).toEqual([
      { name: "A", count: 3 },
      { name: "B", count: 2 },
    ]);
  });
});

describe("parseIndex", () => {
  it("turns the server's paths into presets with category, group and name", () => {
    const idx = parseIndex({
      source_url: "https://github.com/x/y",
      presets: ["Fractal/Nested Circle/Foo - Bar.milk", "Dancer/A/B/c.MILK", "loose.milk", "Dancer/readme.txt", 42, null],
    });
    expect(idx.sourceUrl).toBe("https://github.com/x/y");
    expect(idx.presets).toEqual([
      { id: "Fractal/Nested Circle/Foo - Bar.milk", name: "Foo - Bar", category: "Fractal", group: "Nested Circle" },
      { id: "Dancer/A/B/c.MILK", name: "c", category: "Dancer", group: "A / B" },
    ]);
    expect(metaFromPath("Waveform/x.milk")).toEqual({ id: "Waveform/x.milk", name: "x", category: "Waveform", group: "" });
  });

  it("rejects garbage", () => {
    expect(() => parseIndex(null)).toThrow();
    expect(() => parseIndex({ presets: "nope" })).toThrow();
    expect(parseIndex({ presets: [] }).sourceUrl).toBeNull();
  });
});

describe("validatePreset", () => {
  it("accepts the converted format and rejects malformed data", () => {
    const ok = { baseVals: { zoom: 1 }, shapes: [], waves: [], warp: "", comp: "", init_eqs_eel: "" };
    expect(validatePreset(ok)).toBe(ok);
    expect(() => validatePreset({ ...ok, warp: undefined })).toThrow();
    expect(() => validatePreset({ ...ok, shapes: null })).toThrow();
    expect(() => validatePreset("x")).toThrow();
  });
});
