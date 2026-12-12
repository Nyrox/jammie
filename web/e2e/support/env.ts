// Shared paths and run-wide state passed from global setup to the test workers (via env vars).
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

export const WEB_DIR = path.resolve(here, "..", "..");
export const REPO_ROOT = path.resolve(WEB_DIR, "..");
export const DIST_DIR = path.join(WEB_DIR, "dist");
export const EXE = process.platform === "win32" ? "jammie.exe" : "jammie";
/** Default cargo output (`cargo build -p jammie-server`, no CARGO_TARGET_DIR). */
export const TARGET_DEBUG = path.join(REPO_ROOT, "target", "debug");

/**
 * The freshest server binary in the default target dir. Normally `target/debug/jammie`; when that
 * file is locked (Windows: someone is running it, so cargo can't replace it), cargo still leaves
 * the new build in its build dir (`target/debug/build/jammie-server/<hash>/out/jammie`).
 */
export function newestServerBinary(): { path: string; mtimeMs: number } | null {
  const candidates = [path.join(TARGET_DEBUG, EXE)];
  const buildDir = path.join(TARGET_DEBUG, "build", "jammie-server");
  if (fs.existsSync(buildDir)) {
    for (const h of fs.readdirSync(buildDir)) candidates.push(path.join(buildDir, h, "out", EXE));
  }
  let best: { path: string; mtimeMs: number } | null = null;
  for (const c of candidates) {
    try {
      const st = fs.statSync(c);
      if (st.isFile() && (!best || st.mtimeMs > best.mtimeMs)) best = { path: c, mtimeMs: st.mtimeMs };
    } catch {
      /* missing */
    }
  }
  return best;
}

/** Owner account of every server the suite starts (except the first-run setup spec). */
export const OWNER = { username: "e2e-owner", password: "e2e-password-1234" };

/** Run state written by global setup. */
export interface RunState {
  /** Temp root of this run (fixtures, data dirs, logs). Deleted by teardown. */
  runDir: string;
  /** Generated audio fixtures (see media.ts). */
  fixturesDir: string;
  /** Shared, pre-seeded server (production-like: it serves web/dist). */
  baseURL: string;
  serverPid: number;
  /** Vite dev server proxying to the shared server (dev project). */
  devURL: string | null;
  devPid: number | null;
  /** PIDs file: every process the suite starts is listed here so teardown can reap leftovers. */
  pidsFile: string;
  /** Server binary used by every server of this run. */
  serverBin: string;
}

const STATE_ENV = "JAMMIE_E2E_STATE";

export function saveRunState(s: RunState): void {
  process.env[STATE_ENV] = JSON.stringify(s);
  fs.writeFileSync(path.join(s.runDir, "state.json"), JSON.stringify(s, null, 2));
}

export function runState(): RunState {
  const raw = process.env[STATE_ENV];
  if (!raw) throw new Error("e2e run state missing: global setup did not run");
  return JSON.parse(raw) as RunState;
}

export function newRunDir(): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), "jammie-e2e-"));
}

export function recordPid(pidsFile: string, pid: number, what: string): void {
  fs.appendFileSync(pidsFile, `${pid} ${what}\n`);
}

/** Mark a PID as stopped so teardown doesn't touch it (PIDs get reused). */
export function recordStopped(pidsFile: string, pid: number): void {
  fs.appendFileSync(pidsFile, `-${pid}\n`);
}

/** PIDs started by this run and not stopped yet. */
export function livePids(pidsFile: string): number[] {
  if (!fs.existsSync(pidsFile)) return [];
  const started = new Set<number>();
  for (const line of fs.readFileSync(pidsFile, "utf8").split("\n")) {
    const n = Number(line.split(" ")[0]);
    if (!Number.isInteger(n) || n === 0) continue;
    if (n > 0) started.add(n);
    else started.delete(-n);
  }
  return [...started];
}
