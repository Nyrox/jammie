// Converts MilkDrop presets off the main thread (see convert.ts).
import { convertMilk } from "./convert";
import { PresetUnusableError } from "./common";

export interface ConvertRequest {
  id: number;
  text: string;
}
export type ConvertResponse =
  | { id: number; ok: true; preset: unknown }
  | { id: number; ok: false; unusable: boolean; message: string };

// hlslparser logs syntax errors with console.warn/log; they're reported through the result.
const quiet = /^filename\.hlsl\(\d+\)/;
for (const level of ["log", "warn", "error"] as const) {
  const orig = console[level].bind(console);
  console[level] = (...args: unknown[]) => {
    if (typeof args[0] === "string" && quiet.test(args[0])) return;
    orig(...args);
  };
}

self.onmessage = async (e: MessageEvent<ConvertRequest>) => {
  const { id, text } = e.data;
  let res: ConvertResponse;
  try {
    res = { id, ok: true, preset: await convertMilk(text) };
  } catch (err) {
    res = { id, ok: false, unusable: err instanceof PresetUnusableError, message: err instanceof Error ? err.message : String(err) };
  }
  (self as unknown as Worker).postMessage(res);
};
