// MilkDrop preset catalogue for the visualizer: the preset index served by the Jammie server
// (paths in the projectM "Cream of the Crop" pack) and the navigation logic. Loading and
// converting presets lives in loader.ts.

export interface PresetMeta {
  /** Path in the pack, e.g. "Fractal/Nested Circle/Foo - Bar.milk"; the preset's identity. */
  id: string;
  name: string;
  /** Top-level folder of the pack, e.g. "Fractal". */
  category: string;
  /** Sub-folder(s) within the category, e.g. "Nested Circle"; may be empty. */
  group: string;
}

export interface PresetIndex {
  /** Where the pack comes from, for credits. */
  sourceUrl: string | null;
  presets: PresetMeta[];
}

/** A preset in Butterchurn's (WebAssembly-mode) JSON format; opaque apart from what we check. */
export type ButterchurnPreset = Record<string, unknown> & {
  baseVals: Record<string, number>;
  shapes: unknown[];
  waves: unknown[];
  warp: string;
  comp: string;
};

export function metaFromPath(path: string): PresetMeta {
  const parts = path.split("/");
  const file = parts.pop() ?? path;
  return {
    id: path,
    name: file.replace(/\.milk$/i, ""),
    category: parts[0] ?? "",
    group: parts.slice(1).join(" / "),
  };
}

/** The server's `GET /visualizer/presets` answer. */
export function parseIndex(data: unknown): PresetIndex {
  const d = data as { presets?: unknown; source_url?: unknown } | null;
  if (!d || typeof d !== "object" || !Array.isArray(d.presets)) throw new Error("Invalid preset index");
  const presets = d.presets
    .filter((p): p is string => typeof p === "string" && p.includes("/") && /\.milk$/i.test(p))
    .map(metaFromPath);
  return { sourceUrl: typeof d.source_url === "string" ? d.source_url : null, presets };
}

export function validatePreset(data: unknown): ButterchurnPreset {
  const p = data as Partial<ButterchurnPreset> | null;
  if (
    !p ||
    typeof p !== "object" ||
    !p.baseVals ||
    typeof p.baseVals !== "object" ||
    !Array.isArray(p.shapes) ||
    !Array.isArray(p.waves) ||
    typeof p.warp !== "string" ||
    typeof p.comp !== "string"
  ) {
    throw new Error("Malformed preset");
  }
  return p as ButterchurnPreset;
}

/**
 * Navigation over the preset list: sequential next/previous (wrapping, within an optional
 * category), random picks from a shuffle bag (every preset once before repeats), and presets
 * that failed to load are skipped from then on.
 */
export class PresetDeck {
  private all: PresetMeta[];
  private list: PresetMeta[];
  private pos = -1;
  private bag: number[] = [];
  private broken = new Set<string>();
  private filter: string | null = null;

  constructor(
    presets: PresetMeta[],
    private rng: () => number = Math.random,
  ) {
    this.all = presets;
    this.list = presets;
  }

  get current(): PresetMeta | null {
    return this.list[this.pos] ?? null;
  }

  get category(): string | null {
    return this.filter;
  }

  /** Presets that can still be shown (in the current category). */
  get size(): number {
    return this.list.reduce((n, p) => n + (this.broken.has(p.id) ? 0 : 1), 0);
  }

  /** Categories with the number of presets in each, in index order. */
  categories(): { name: string; count: number }[] {
    const m = new Map<string, number>();
    for (const p of this.all) m.set(p.category, (m.get(p.category) ?? 0) + 1);
    return [...m].map(([name, count]) => ({ name, count }));
  }

  /** Restrict navigation to one category (null for all). Keeps the current preset if it's in it. */
  setCategory(category: string | null): void {
    if (category !== null && !this.all.some((p) => p.category === category)) category = null;
    const cur = this.current;
    this.filter = category;
    this.list = category === null ? this.all : this.all.filter((p) => p.category === category);
    this.pos = cur ? this.list.findIndex((p) => p.id === cur.id) : -1;
    this.bag = [];
  }

  /** Make `id` current (if known and in the current category). */
  select(id: string): PresetMeta | null {
    const i = this.list.findIndex((p) => p.id === id);
    if (i < 0) return null;
    this.pos = i;
    return this.list[i];
  }

  /** The next (dir 1) or previous (dir -1) usable preset, wrapping around. */
  step(dir: 1 | -1): PresetMeta | null {
    const n = this.list.length;
    if (n === 0) return null;
    let i = this.pos < 0 ? (dir === 1 ? -1 : 0) : this.pos;
    for (let k = 0; k < n; k++) {
      i = (((i + dir) % n) + n) % n;
      if (!this.broken.has(this.list[i].id)) {
        this.pos = i;
        return this.list[i];
      }
    }
    return null;
  }

  /** A random usable preset other than the current one (unless it's the only one). */
  random(): PresetMeta | null {
    const n = this.list.length;
    for (let refills = 0; refills < 2; refills++) {
      while (this.bag.length) {
        const i = this.bag.pop()!;
        const p = this.list[i];
        if (p && !this.broken.has(p.id) && i !== this.pos) {
          this.pos = i;
          return p;
        }
      }
      this.bag = shuffle(
        Array.from({ length: n }, (_, i) => i),
        this.rng,
      );
    }
    // Only the current preset is usable.
    const cur = this.current;
    return cur && !this.broken.has(cur.id) ? cur : null;
  }

  markBroken(id: string): void {
    this.broken.add(id);
  }

  isBroken(id: string): boolean {
    return this.broken.has(id);
  }
}

function shuffle<T>(a: T[], rng: () => number): T[] {
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(rng() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}
