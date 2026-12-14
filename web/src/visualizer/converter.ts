// Main-thread side of the preset converter: one lazily started worker (convert.worker.ts).
import { PresetUnusableError } from "./common";
import type { ConvertRequest, ConvertResponse } from "./convert.worker";
import type { ButterchurnPreset } from "./presets";

let worker: Worker | null = null;
let seq = 0;
const pending = new Map<number, { resolve: (p: ButterchurnPreset) => void; reject: (e: Error) => void }>();

function failAll(message: string) {
  for (const p of pending.values()) p.reject(new Error(message));
  pending.clear();
}

function getWorker(): Worker {
  if (worker) return worker;
  const w = new Worker(new URL("./convert.worker.ts", import.meta.url));
  w.onmessage = (e: MessageEvent<ConvertResponse>) => {
    const r = e.data;
    const p = pending.get(r.id);
    if (!p) return;
    pending.delete(r.id);
    if (r.ok) p.resolve(r.preset as ButterchurnPreset);
    else p.reject(r.unusable ? new PresetUnusableError(r.message) : new Error(r.message));
  };
  w.onerror = (e) => {
    // The worker itself failed (e.g. its script didn't load). Start a new one next time.
    console.warn("Visualizer: preset converter worker failed", e.message);
    w.terminate();
    if (worker === w) worker = null;
    failAll("the preset converter failed to start");
  };
  worker = w;
  return w;
}

/** Convert a `.milk` file's text. Rejects with PresetUnusableError if the preset can't work. */
export function convertPreset(text: string): Promise<ButterchurnPreset> {
  const w = getWorker();
  const id = ++seq;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    w.postMessage({ id, text } satisfies ConvertRequest);
  });
}

/** Stop the worker (the visualizer closed). */
export function stopConverter(): void {
  worker?.terminate();
  worker = null;
  failAll("the preset converter was stopped");
}
