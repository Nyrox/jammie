import { create } from "zustand";
import { ensureLocalServer, usesLocalServer } from "@/lib/localServer";
import { isNative, setAuthToken } from "@/lib/native";
import { api } from "@/api/endpoints";
import { ApiRequestError, setUnauthorizedHandler } from "@/api/client";
import type { DeviceSettings, Me, ServerInfo } from "@/api/types";
import { browserDeviceName } from "@/lib/utils";

export type AuthStatus = "loading" | "setup" | "login" | "authed" | "unreachable";

interface AuthStore {
  status: AuthStatus;
  me: Me | null;
  server: ServerInfo | null;
  bootstrap(): Promise<void>;
  login(username: string, password: string): Promise<void>;
  setup(username: string, password: string): Promise<void>;
  logout(): Promise<void>;
  refreshMe(): Promise<void>;
  refreshServer(): Promise<void>;
  deviceSettings(): DeviceSettings;
  /** Called on any 401. */
  unauthorized(): void;
}

const CACHED_ME = "jammie-me";
const CACHED_SERVER = "jammie-server";
/** A session check triggered by a 401 is in flight. */
let verifying = false;

function cache<T>(key: string, v?: T | null): T | null {
  try {
    if (v === undefined) {
      const raw = localStorage.getItem(key);
      return raw ? (JSON.parse(raw) as T) : null;
    }
    if (v === null) localStorage.removeItem(key);
    else localStorage.setItem(key, JSON.stringify(v));
  } catch {
    /* storage unavailable */
  }
  return v ?? null;
}

export const useAuth = create<AuthStore>()((set, get) => ({
  status: "loading",
  me: null,
  server: null,

  async bootstrap() {
    // Running Jammie on this phone: start it first.
    if (usesLocalServer()) await ensureLocalServer().catch(() => undefined);
    try {
      const server = await api.server.info();
      cache(CACHED_SERVER, server);
      set({ server });
      if (server.setup_required) {
        set({ status: "setup" });
        return;
      }
      try {
        const me = await api.auth.me();
        cache(CACHED_ME, me);
        set({ me, status: "authed" });
      } catch (e) {
        if (e instanceof ApiRequestError && e.status === 401) set({ status: "login", me: null });
        else throw e;
      }
    } catch (e) {
      // Offline / server unreachable: run from the cached identity (offline mode).
      const me = cache<Me>(CACHED_ME);
      const server = cache<ServerInfo>(CACHED_SERVER);
      if (me) set({ me, server, status: "authed" });
      else set({ status: e instanceof ApiRequestError && e.isNetwork ? "unreachable" : "login" });
    }
  },

  async login(username, password) {
    const res = await api.auth.login({ username, password, device_name: browserDeviceName(), platform: isNative ? "android" : "web" });
    if (isNative) setAuthToken(res.token);
    const me: Me = { username, device: res.device };
    cache(CACHED_ME, me);
    set({ me, status: "authed" });
    void get().refreshMe();
  },

  async setup(username, password) {
    const res = await api.auth.setup({ username, password, device_name: browserDeviceName(), platform: isNative ? "android" : "web" });
    if (isNative) setAuthToken(res.token);
    const me: Me = { username, device: res.device };
    cache(CACHED_ME, me);
    set({ me, status: "authed" });
    void get().refreshServer();
  },

  async logout() {
    try {
      await api.auth.logout();
    } catch {
      /* ignore */
    }
    cache(CACHED_ME, null);
    setAuthToken(null);
    set({ me: null, status: "login" });
  },

  async refreshMe() {
    try {
      const me = await api.auth.me();
      cache(CACHED_ME, me);
      set({ me });
    } catch {
      /* keep cached */
    }
  },

  async refreshServer() {
    try {
      const server = await api.server.info();
      cache(CACHED_SERVER, server);
      set({ server });
    } catch {
      /* ignore */
    }
  },

  deviceSettings() {
    return get().me?.device.settings ?? { stream_quality: "original", offline_quality: "high" };
  },

  unauthorized() {
    if (get().status !== "authed" || verifying) return;
    // Third-party credential rejections (a wrong Jellyfin password, an expired Spotify
    // session) come back as 422, so a 401 should mean our session is gone. Still confirm it
    // with /auth/me before signing out: a proxy or an older server may answer 401 for other reasons.
    verifying = true;
    api.auth
      .me()
      .then(
        (me) => {
          cache(CACHED_ME, me);
          set({ me });
        },
        (e) => {
          if (e instanceof ApiRequestError && e.status === 401 && get().status === "authed") {
            cache(CACHED_ME, null);
            set({ status: "login", me: null });
          }
        },
      )
      .finally(() => {
        verifying = false;
      });
  },
}));

setUnauthorizedHandler(() => useAuth.getState().unauthorized());
