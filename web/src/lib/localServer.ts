// "Run Jammie on this phone": the Android app ships the Jammie server and runs it on the
// Syncthing-synced data folder. The app then talks to it at LOCAL_ORIGIN.
import { registerPlugin } from "@capacitor/core";
import { isNative, serverOrigin } from "./native";

export interface LocalServerInfo {
  /** This build includes the server (built with the Android NDK). */
  available: boolean;
  running: boolean;
  /** "All files access" granted (the synced folder lives in shared storage). */
  storageGranted: boolean;
}

interface LocalServerPlugin {
  info(): Promise<LocalServerInfo>;
  requestStorage(): Promise<{ granted: boolean }>;
  /** Start unless another device's in-use marker is in the folder (`force` ignores it). */
  start(o: { dataDir: string; env: Record<string, string>; force?: boolean }): Promise<{ started: boolean; inUseBy?: string }>;
  stop(): Promise<void>;
}

export const LocalServer = registerPlugin<LocalServerPlugin>("JammieServer");
export const LOCAL_ORIGIN = "http://127.0.0.1:8484";

const KEY = "jammie.localServer";

export interface LocalServerConfig {
  dataDir: string;
  s3Endpoint: string;
  s3Region: string;
  s3Bucket: string;
  s3Access: string;
  s3Secret: string;
}

export const DEFAULT_DATA_DIR = "/storage/emulated/0/Syncthing/jammie-db";

export function localConfig(): LocalServerConfig | null {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? (JSON.parse(raw) as LocalServerConfig) : null;
  } catch {
    return null;
  }
}

export function saveLocalConfig(c: LocalServerConfig | null): void {
  if (c) localStorage.setItem(KEY, JSON.stringify(c));
  else localStorage.removeItem(KEY);
}

/** The app is set to run its own server. */
export function usesLocalServer(): boolean {
  return isNative && serverOrigin() === LOCAL_ORIGIN && !!localConfig();
}

function envFor(c: LocalServerConfig): Record<string, string> {
  const env: Record<string, string> = {
    JAMMIE_STORAGE: "s3",
    JAMMIE_S3_ENDPOINT: c.s3Endpoint,
    JAMMIE_S3_BUCKET: c.s3Bucket,
    JAMMIE_S3_ACCESS: c.s3Access,
    JAMMIE_S3_SECRET: c.s3Secret,
  };
  if (c.s3Region) env.JAMMIE_S3_REGION = c.s3Region;
  return env;
}

async function healthy(): Promise<boolean> {
  try {
    const r = await fetch(`${LOCAL_ORIGIN}/healthz`, { cache: "no-store" });
    return r.ok;
  } catch {
    return false;
  }
}

/** Start the phone's server (if it isn't running) and wait until it answers. */
export async function ensureLocalServer(force = false): Promise<{ ok: boolean; inUseBy?: string; error?: string }> {
  const c = localConfig();
  if (!c) return { ok: false, error: "Not set up" };
  if (await healthy()) return { ok: true };
  const r = await LocalServer.start({ dataDir: c.dataDir, env: envFor(c), force });
  if (!r.started) return { ok: false, inUseBy: r.inUseBy };
  for (let i = 0; i < 60; i++) {
    if (await healthy()) return { ok: true };
    await new Promise((res) => setTimeout(res, 500));
  }
  return { ok: false, error: "The server didn't start: see the notification or try again" };
}
