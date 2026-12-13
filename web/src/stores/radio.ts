import { create } from "zustand";
import type { RadioRequest, RadioResponse, RadioTrack, Seed } from "@/api/types";

interface RadioStore {
  last: RadioResponse | null;
  seeds: Seed[];
  /** The request behind `last` (preset, weights, …), reused when endless mode extends it. */
  request: Partial<RadioRequest> | null;
  /** Reasons keyed by library track id or `provider:remoteId`. */
  reasons: Record<string, RadioTrack>;
  setLast(r: RadioResponse, seeds: Seed[], request?: Partial<RadioRequest>): void;
  /** Keep explanations for tracks added later (endless mode) without dropping the earlier ones. */
  addReasons(tracks: RadioTrack[]): void;
}

export function radioKey(t: RadioTrack): string | null {
  if (t.track) return t.track.id;
  if (t.remote) return `${t.remote.provider}:${t.remote.id}`;
  return null;
}

function keyed(tracks: RadioTrack[]): Record<string, RadioTrack> {
  const reasons: Record<string, RadioTrack> = {};
  for (const t of tracks) {
    const k = radioKey(t);
    if (k) reasons[k] = t;
  }
  return reasons;
}

export const useRadio = create<RadioStore>()((set, get) => ({
  last: null,
  seeds: [],
  request: null,
  reasons: {},
  setLast: (r, seeds, request) => set({ last: r, seeds, request: request ?? null, reasons: keyed(r.tracks) }),
  addReasons: (tracks) => set({ reasons: { ...get().reasons, ...keyed(tracks) } }),
}));
