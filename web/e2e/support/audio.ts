// Observe the app's <audio> elements. The engine creates them with `new Audio()` (never attached
// to the DOM), so an init script wraps the constructor and keeps a registry on `window`.
import { expect, type Page } from "@playwright/test";

declare global {
  interface Window {
    __e2eAudio?: HTMLAudioElement[];
    __e2eMediaErrors?: string[];
  }
}

export async function instrumentAudio(page: Page) {
  await page.addInitScript(() => {
    const NativeAudio = window.Audio;
    const registry: HTMLAudioElement[] = [];
    const errors: string[] = [];
    window.__e2eAudio = registry;
    window.__e2eMediaErrors = errors;
    const track = (el: HTMLAudioElement) => {
      registry.push(el);
      el.addEventListener("error", () => {
        const e = el.error;
        errors.push(`${e?.code ?? "?"}: ${e?.message ?? "media error"} (${el.currentSrc})`);
      });
      return el;
    };
    function Audio(src?: string) {
      return track(new NativeAudio(src));
    }
    Audio.prototype = NativeAudio.prototype;
    (window as unknown as { Audio: unknown }).Audio = Audio;
  });
}

export interface AudioState {
  src: string;
  currentTime: number;
  duration: number;
  paused: boolean;
  error: string | null;
}

/** The element that is currently playing (or the most advanced one). */
export async function activeAudio(page: Page): Promise<AudioState | null> {
  return page.evaluate(() => {
    const els = window.__e2eAudio ?? [];
    const pick = els.find((e) => !e.paused && e.currentSrc) ?? els.filter((e) => e.currentSrc).sort((a, b) => b.currentTime - a.currentTime)[0];
    if (!pick) return null;
    return {
      src: pick.currentSrc,
      currentTime: pick.currentTime,
      duration: pick.duration,
      paused: pick.paused,
      error: pick.error ? `${pick.error.code}: ${pick.error.message}` : null,
    };
  });
}

export async function mediaErrors(page: Page): Promise<string[]> {
  return page.evaluate(() => window.__e2eMediaErrors ?? []);
}

/** Assert that audio is really playing: an element is unpaused and its clock moves. */
export async function expectAudioAdvancing(page: Page, minAdvance = 0.6) {
  let first: AudioState | null = null;
  await expect
    .poll(
      async () => {
        const s = await activeAudio(page);
        if (!s || s.paused) return "not playing";
        if (!first || first.src !== s.src) {
          first = s;
          return "waiting";
        }
        return s.currentTime - first.currentTime >= minAdvance ? "advancing" : "waiting";
      },
      { timeout: 20_000, intervals: [250] },
    )
    .toBe("advancing");
  expect(await mediaErrors(page)).toEqual([]);
}

export async function expectAudioPaused(page: Page) {
  await expect.poll(async () => (await activeAudio(page))?.paused ?? true, { timeout: 15_000 }).toBe(true);
  const t1 = (await activeAudio(page))?.currentTime ?? 0;
  await page.waitForTimeout(700);
  const t2 = (await activeAudio(page))?.currentTime ?? 0;
  expect(Math.abs(t2 - t1)).toBeLessThan(0.05);
}
