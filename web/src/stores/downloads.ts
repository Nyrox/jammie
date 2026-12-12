import { create } from "zustand";
import type { DevicePin } from "@/api/types";

export interface DownloadProgress {
  loaded: number;
  total: number;
}

interface DownloadsStore {
  /** Track ids with a complete local copy. */
  downloaded: Set<string>;
  active: Record<string, DownloadProgress>;
  pending: number;
  failed: Record<string, string>;
  pins: DevicePin[];
  bytes: number;
  setDownloaded(ids: Iterable<string>, bytes: number): void;
  markDownloaded(id: string, size: number): void;
  markRemoved(id: string, size: number): void;
  setActive(id: string, p: DownloadProgress | null): void;
  setPending(n: number): void;
  setFailed(id: string, err: string | null): void;
  setPins(p: DevicePin[]): void;
}

export const useDownloads = create<DownloadsStore>()((set, get) => ({
  downloaded: new Set(),
  active: {},
  pending: 0,
  failed: {},
  pins: [],
  bytes: 0,
  setDownloaded: (ids, bytes) => set({ downloaded: new Set(ids), bytes }),
  markDownloaded: (id, size) => {
    const d = new Set(get().downloaded);
    d.add(id);
    set({ downloaded: d, bytes: get().bytes + size });
  },
  markRemoved: (id, size) => {
    const d = new Set(get().downloaded);
    d.delete(id);
    set({ downloaded: d, bytes: Math.max(0, get().bytes - size) });
  },
  setActive: (id, p) => {
    const a = { ...get().active };
    if (p) a[id] = p;
    else delete a[id];
    set({ active: a });
  },
  setPending: (n) => set({ pending: n }),
  setFailed: (id, err) => {
    const f = { ...get().failed };
    if (err) f[id] = err;
    else delete f[id];
    set({ failed: f });
  },
  setPins: (p) => set({ pins: p }),
}));

export function pinKey(p: Pick<DevicePin, "entity_type" | "entity_id">): string {
  return `${p.entity_type}:${p.entity_id}`;
}
