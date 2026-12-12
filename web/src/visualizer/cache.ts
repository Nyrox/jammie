// Local store for the visualizer: converted presets (so a preset shown before loads instantly and
// offline), presets known not to work (skipped from then on), and the last preset index. Its own
// IndexedDB database, separate from the offline library.
import Dexie, { type Table } from "dexie";
import { CONVERTER_VERSION } from "./common";
import type { ButterchurnPreset } from "./presets";

interface ConvertedRow {
  path: string;
  version: number;
  preset: ButterchurnPreset;
  usedAt: number;
}

interface BrokenRow {
  path: string;
  version: number;
  reason: string;
}

interface MetaRow {
  key: string;
  value: unknown;
}

/** Converted presets kept; the least recently shown beyond this are dropped. */
const MAX_CONVERTED = 500;

class VisualizerDB extends Dexie {
  converted!: Table<ConvertedRow, string>;
  broken!: Table<BrokenRow, string>;
  meta!: Table<MetaRow, string>;

  constructor() {
    super("jammie-visualizer");
    this.version(1).stores({ converted: "&path, usedAt", broken: "&path", meta: "&key" });
  }
}

let db: VisualizerDB | null = null;
const getDb = () => (db ??= new VisualizerDB());

/** Errors from IndexedDB (private mode, quota, …) must never break the visualizer. */
async function safe<T>(fn: () => Promise<T>, fallback: T): Promise<T> {
  try {
    return await fn();
  } catch (e) {
    console.warn("Visualizer cache unavailable", e);
    return fallback;
  }
}

export function getConverted(path: string): Promise<ButterchurnPreset | null> {
  return safe(async () => {
    const row = await getDb().converted.get(path);
    if (!row || row.version !== CONVERTER_VERSION) return null;
    void getDb().converted.update(path, { usedAt: Date.now() });
    return row.preset;
  }, null);
}

export function putConverted(path: string, preset: ButterchurnPreset): Promise<void> {
  return safe(async () => {
    const t = getDb().converted;
    await t.put({ path, version: CONVERTER_VERSION, preset, usedAt: Date.now() });
    const n = await t.count();
    if (n > MAX_CONVERTED) {
      const old = await t.orderBy("usedAt").limit(n - MAX_CONVERTED).primaryKeys();
      await t.bulkDelete(old);
    }
  }, undefined);
}

/** Paths of presets that didn't work with the current converter. */
export function getBroken(): Promise<Set<string>> {
  return safe(async () => {
    const rows = await getDb().broken.toArray();
    return new Set(rows.filter((r) => r.version === CONVERTER_VERSION).map((r) => r.path));
  }, new Set<string>());
}

export function putBroken(path: string, reason: string): Promise<void> {
  return safe(async () => {
    await getDb().broken.put({ path, version: CONVERTER_VERSION, reason });
    await getDb().converted.delete(path);
  }, undefined);
}

export function getMeta<T>(key: string): Promise<T | undefined> {
  return safe(async () => (await getDb().meta.get(key))?.value as T | undefined, undefined);
}

export function putMeta(key: string, value: unknown): Promise<void> {
  return safe(async () => void (await getDb().meta.put({ key, value })), undefined);
}
