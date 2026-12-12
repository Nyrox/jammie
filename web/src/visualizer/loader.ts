// Fetching presets for the visualizer: the index from the server (kept locally for offline use),
// and each preset's .milk file, converted in a worker and cached in IndexedDB.
import { API_BASE, request } from "@/api/client";
import { getConverted, getMeta, putConverted, putMeta } from "./cache";
import { PresetUnusableError } from "./common";
import { convertPreset } from "./converter";
import { parseIndex, validatePreset, type ButterchurnPreset, type PresetIndex, type PresetMeta } from "./presets";

export const LICENSE_URL = `${API_BASE}/visualizer/license`;

let indexPromise: Promise<PresetIndex> | null = null;

/** The preset index: from the server, or the copy from last time when that fails (offline). */
export function loadPresetIndex(): Promise<PresetIndex> {
  indexPromise ??= (async () => {
    try {
      const data = await request<unknown>("GET", "/visualizer/presets");
      const index = parseIndex(data);
      void putMeta("index", data);
      return index;
    } catch (e) {
      const saved = await getMeta<unknown>("index");
      if (saved) return parseIndex(saved);
      throw e;
    }
  })().catch((e: unknown) => {
    indexPromise = null;
    throw e;
  });
  return indexPromise;
}

async function fetchMilk(path: string): Promise<string> {
  const res = await fetch(`${API_BASE}/visualizer/preset?${new URLSearchParams({ path })}`, { credentials: "include" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  // .milk files are Windows-1252 text.
  return new TextDecoder("windows-1252").decode(await res.arrayBuffer());
}

const inFlight = new Map<string, Promise<ButterchurnPreset>>();

/**
 * A preset ready for Butterchurn. Rejects with PresetUnusableError when it can't be converted;
 * other errors (network) are worth retrying later.
 */
export function loadPreset(meta: PresetMeta): Promise<ButterchurnPreset> {
  let p = inFlight.get(meta.id);
  if (!p) {
    p = (async () => {
      const cached = await getConverted(meta.id);
      if (cached) return cached;
      const converted = await convertPreset(await fetchMilk(meta.id));
      let preset: ButterchurnPreset;
      try {
        preset = validatePreset(converted);
      } catch (e) {
        throw new PresetUnusableError(e instanceof Error ? e.message : String(e));
      }
      void putConverted(meta.id, preset);
      return preset;
    })().finally(() => inFlight.delete(meta.id));
    inFlight.set(meta.id, p);
  }
  return p;
}
