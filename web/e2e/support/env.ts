// Shared paths and run-wide state passed from global setup to the test workers (via env vars).
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

export const WEB_DIR = path.resolve(here, "..", "..");
export const REPO_ROOT = path.resolve(WEB_DIR, "..");
export const DIST_DIR = path.join(WEB_DIR, "dist");
export const SERVER_BIN = path.join(REPO_ROOT, "target", "debug", process.platform === "win32" ? "jammie.exe" : "jammie");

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
