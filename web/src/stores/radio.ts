import { create } from "zustand";
import type { RadioResponse, RadioTrack, Seed } from "@/api/types";

interface RadioStore {
  last: RadioResponse | null;
  seeds: Seed[];
  /** Reasons keyed by library track id or `provider:remoteId`. */
  reasons: Record<string, RadioTrack>;
  setLast(r: RadioResponse, seeds: Seed[]): void;
}

export function radioKey(t: RadioTrack): string | null {
  if (t.track) return t.track.id;
  if (t.remote) return `${t.remote.provider}:${t.remote.id}`;
  return null;
}

export const useRadio = create<RadioStore>()((set) => ({
  last: null,
  seeds: [],
  reasons: {},
  setLast: (r, seeds) => {
    const reasons: Record<string, RadioTrack> = {};
    for (const t of r.tracks) {
      const k = radioKey(t);
      if (k) reasons[k] = t;
    }
    set({ last: r, seeds, reasons });
  },
}));
