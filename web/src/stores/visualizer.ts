import { create } from "zustand";
import { persist } from "zustand/middleware";

export const CYCLE_CHOICES = [10, 20, 30, 60] as const;

interface VisualizerStore {
  open: boolean;
  /** Switch to a random preset every `cycleSec` seconds. */
  autoCycle: boolean;
  cycleSec: number;
  /** Restrict presets to one category of the pack (null for all). */
  category: string | null;
  /** Last shown preset, resumed when the visualizer opens again. */
  presetId: string | null;
  setOpen(v: boolean): void;
  setAutoCycle(v: boolean): void;
  setCycleSec(v: number): void;
  setCategory(v: string | null): void;
  setPresetId(v: string | null): void;
}

export const useVisualizer = create<VisualizerStore>()(
  persist(
    (set) => ({
      open: false,
      autoCycle: true,
      cycleSec: 20,
      category: null,
      presetId: null,
      setOpen: (v) => set({ open: v }),
      setAutoCycle: (v) => set({ autoCycle: v }),
      setCycleSec: (v) => set({ cycleSec: v }),
      setCategory: (v) => set({ category: v }),
      setPresetId: (v) => set({ presetId: v }),
    }),
    {
      name: "jammie-visualizer",
      partialize: (s) => ({ autoCycle: s.autoCycle, cycleSec: s.cycleSec, category: s.category, presetId: s.presetId }),
    },
  ),
);
