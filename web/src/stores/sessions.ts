import { create } from "zustand";
import type { SessionInfo } from "@/api/types";

interface SessionsStore {
  sessions: Record<string, SessionInfo>;
  setAll(list: SessionInfo[]): void;
  upsert(s: SessionInfo): void;
  ended(deviceId: string): void;
}

export const useSessions = create<SessionsStore>()((set, get) => ({
  sessions: {},
  setAll: (list) => set({ sessions: Object.fromEntries(list.map((s) => [s.device_id, s])) }),
  upsert: (s) => set({ sessions: { ...get().sessions, [s.device_id]: s } }),
  ended: (id) => {
    const cur = get().sessions[id];
    if (!cur) return;
    set({ sessions: { ...get().sessions, [id]: { ...cur, online: false, state: cur.state ? { ...cur.state, playing: false } : null } } });
  },
}));
