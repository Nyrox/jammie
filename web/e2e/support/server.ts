// Starts and stops `jammie serve` processes (debug binary from the default target dir).
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { DIST_DIR, OWNER, recordPid, recordStopped } from "./env";

export interface ServerOptions {
  /** Server executable. */
  bin: string;
  /** Parent directory; the server gets `<dir>/data`, `<dir>/cache` and `<dir>/server.log`. */
  dir: string;
  /** Create the owner account from env (default true). False = first-run setup screen. */
  owner?: boolean;
  /** `JAMMIE_IMPORT_ROOTS` (folder importer). */
  importRoots?: string[];
  /** Record the PID here so global teardown can reap it if a worker dies. */
  pidsFile?: string;
  env?: Record<string, string>;
}

export interface Server {
  url: string;
  port: number;
  pid: number;
  dir: string;
  logFile: string;
  stop(): Promise<void>;
}

/** A free TCP port on 127.0.0.1 (never 8080 / 5173: those belong to the user's own instances). */
export async function freePort(): Promise<number> {
  for (;;) {
    const port = await new Promise<number>((resolve, reject) => {
      const srv = net.createServer();
      srv.unref();
      srv.on("error", reject);
      srv.listen(0, "127.0.0.1", () => {
        const p = (srv.address() as net.AddressInfo).port;
        srv.close(() => resolve(p));
      });
    });
    if (port !== 8080 && port !== 5173) return port;
  }
}

/**
 * Environment that keeps the server off the internet: every outbound HTTP(S) request goes to a
 * dead proxy (connection refused, fails fast), except loopback (mock Jellyfin). Enrichment that
 * runs automatically after imports (MusicBrainz artist lookups, Wikipedia bios) therefore fails
 * deterministically instead of depending on the network.
 */
export function offlineEnv(): Record<string, string> {
  const dead = "http://127.0.0.1:9";
  return {
    HTTP_PROXY: dead,
    HTTPS_PROXY: dead,
    ALL_PROXY: dead,
    http_proxy: dead,
    https_proxy: dead,
    all_proxy: dead,
    NO_PROXY: "127.0.0.1,localhost",
    no_proxy: "127.0.0.1,localhost",
  };
}

export async function waitForReady(url: string, child: ChildProcess | null, timeoutMs = 60_000, logFile?: string): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  let last = "";
  while (Date.now() < deadline) {
    if (child && child.exitCode !== null) {
      const log = logFile && fs.existsSync(logFile) ? fs.readFileSync(logFile, "utf8").slice(-4000) : "";
      throw new Error(`server exited early with code ${child.exitCode}\n${log}`);
    }
    try {
      const r = await fetch(`${url}/readyz`);
      if (r.ok) return;
      last = `HTTP ${r.status}`;
    } catch (e) {
      last = String(e);
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`server at ${url} not ready after ${timeoutMs} ms (${last})`);
}

/** Kill a process we started (and its children on Windows). */
export function killPid(pid: number): void {
  try {
    if (process.platform === "win32") {
      spawnSync("taskkill", ["/pid", String(pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
    } else {
      process.kill(pid, "SIGTERM");
    }
  } catch {
    /* already gone */
  }
}

export function isAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function waitExit(child: ChildProcess, ms: number): Promise<boolean> {
  if (child.exitCode !== null || child.signalCode !== null) return true;
  return new Promise((resolve) => {
    const t = setTimeout(() => resolve(false), ms);
    child.once("exit", () => {
      clearTimeout(t);
      resolve(true);
    });
  });
}

export async function startServer(opts: ServerOptions): Promise<Server> {
  if (!fs.existsSync(opts.bin)) throw new Error(`server binary missing: ${opts.bin} (run cargo build -p jammie-server)`);
  const port = await freePort();
  const dataDir = path.join(opts.dir, "data");
  const cacheDir = path.join(opts.dir, "cache");
  fs.mkdirSync(dataDir, { recursive: true });
  fs.mkdirSync(cacheDir, { recursive: true });
  const logFile = path.join(opts.dir, "server.log");
  const log = fs.openSync(logFile, "a");

  const env: Record<string, string> = {};
  // Drop inherited JAMMIE_* / proxy settings so the user's environment can't leak in.
  for (const [k, v] of Object.entries(process.env)) {
    if (v === undefined || k.startsWith("JAMMIE_") || /^(https?|all|no)_proxy$/i.test(k)) continue;
    env[k] = v;
  }
  Object.assign(env, offlineEnv(), {
    JAMMIE_LISTEN: `127.0.0.1:${port}`,
    JAMMIE_STORAGE: "fs",
    JAMMIE_DATA_DIR: dataDir,
    JAMMIE_CACHE_DIR: cacheDir,
    JAMMIE_WEB_DIR: DIST_DIR,
    JAMMIE_BACKUP_INTERVAL_HOURS: "0",
    JAMMIE_BACKUP_RESTORE: "false",
    // No yt-dlp: remote sources stay unconfigured.
    JAMMIE_YTDLP: "jammie-e2e-no-ytdlp",
    RUST_LOG: process.env.JAMMIE_E2E_RUST_LOG ?? "info",
  });
  if (opts.owner !== false) {
    env.JAMMIE_OWNER_USERNAME = OWNER.username;
    env.JAMMIE_OWNER_PASSWORD = OWNER.password;
  }
  if (opts.importRoots?.length) env.JAMMIE_IMPORT_ROOTS = opts.importRoots.join(process.platform === "win32" ? ";" : ":");
  Object.assign(env, opts.env ?? {});

  const child = spawn(opts.bin, ["serve"], { cwd: opts.dir, env, stdio: ["ignore", log, log], windowsHide: true });
  fs.closeSync(log);
  if (!child.pid) throw new Error("failed to spawn the server");
  if (opts.pidsFile) recordPid(opts.pidsFile, child.pid, `jammie ${port}`);
  const url = `http://127.0.0.1:${port}`;
  try {
    await waitForReady(url, child, 90_000, logFile);
  } catch (e) {
    killPid(child.pid);
    throw e;
  }
  return {
    url,
    port,
    pid: child.pid,
    dir: opts.dir,
    logFile,
    async stop() {
      if (opts.pidsFile) recordStopped(opts.pidsFile, child.pid!);
      if (child.exitCode !== null) return;
      if (process.platform === "win32") {
        killPid(child.pid!);
      } else {
        child.kill("SIGTERM");
        if (!(await waitExit(child, 10_000))) child.kill("SIGKILL");
      }
      await waitExit(child, 10_000);
    },
  };
}
