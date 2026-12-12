import { create } from "zustand";

interface NetStore {
  /** Browser reports connectivity. */
  online: boolean;
  /** The server answered recently (websocket connected or a request succeeded). */
  serverReachable: boolean;
  wsConnected: boolean;
  outboxCount: number;
  syncing: boolean;
  lastSyncAt: number | null;
  syncError: string | null;
  setOnline(v: boolean): void;
  setServerReachable(v: boolean): void;
  setWsConnected(v: boolean): void;
  setOutboxCount(n: number): void;
  setSyncing(v: boolean, error?: string | null): void;
}

export const useNet = create<NetStore>()((set) => ({
  online: typeof navigator === "undefined" ? true : navigator.onLine,
  serverReachable: true,
  wsConnected: false,
  outboxCount: 0,
  syncing: false,
  lastSyncAt: null,
  syncError: null,
  setOnline: (v) => set({ online: v }),
  setServerReachable: (v) => set({ serverReachable: v }),
  setWsConnected: (v) => set({ wsConnected: v, ...(v ? { serverReachable: true } : {}) }),
  setOutboxCount: (n) => set({ outboxCount: n }),
  setSyncing: (v, error = null) =>
    set((s) => ({ syncing: v, syncError: error, lastSyncAt: !v && !error ? Date.now() : s.lastSyncAt })),
}));

/** Offline mode = browser offline or server unreachable. */
export function isOffline(): boolean {
  const s = useNet.getState();
  return !s.online || !s.serverReachable;
}

export function useOffline(): boolean {
  return useNet((s) => !s.online || !s.serverReachable);
}
