// Builds the web client and the server, generates audio fixtures, starts the shared server
// (fresh data dir, free port) and seeds it, then starts the Vite dev server for the dev project.
//
// Env knobs:
//   E2E_SKIP_BUILD=1      reuse web/dist and target/debug/jammie as they are
//   E2E_NO_DEV=1          don't start the Vite dev server (dev project specs will be skipped)
//   E2E_KEEP=1            keep the temp run dir (server logs, data) after the run
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import type { FullConfig } from "@playwright/test";
import { Api, filesUnder } from "./support/api";
import { EXE, REPO_ROOT, WEB_DIR, livePids, newRunDir, newestServerBinary, recordPid, saveRunState } from "./support/env";
import { generateFixtures } from "./support/media";
import { freePort, isAlive, killPid, startServer, waitForReady } from "./support/server";

function sh(cmd: string, args: string[], cwd: string, what: string): void {
  const started = Date.now();
  console.log(`[e2e] ${what}…`);
  // `shell` is needed on Windows for pnpm (a .cmd shim); args are constants.
  const r =
    process.platform === "win32"
      ? spawnSync([cmd, ...args].join(" "), { cwd, stdio: "inherit", shell: true })
      : spawnSync(cmd, args, { cwd, stdio: "inherit" });
  if (r.status !== 0) throw new Error(`${what} failed (exit ${r.status})`);
  console.log(`[e2e] ${what} done in ${((Date.now() - started) / 1000).toFixed(1)} s`);
}

/**
 * Build (unless skipped) and return the server binary to run. On Windows a running executable
 * can't be replaced, so (1) if someone runs target/debug/jammie.exe, cargo fails at the very end
 * after producing the new binary in its build dir — use that one; (2) the suite runs a private
 * copy so its servers never lock the shared target dir for other builds.
 */
function serverBinary(runDir: string): string {
  if (!process.env.E2E_SKIP_BUILD) {
    const started = Date.now();
    console.log("[e2e] building the server (cargo build -p jammie-server)…");
    const r = spawnSync("cargo", ["build", "-p", "jammie-server"], {
      cwd: REPO_ROOT,
      stdio: ["ignore", "inherit", "pipe"],
      encoding: "utf8",
      maxBuffer: 256 * 1024 * 1024,
    });
    process.stderr.write(r.stderr ?? "");
    // Compiled and linked, but the final copy to target/debug failed: the exe is in use.
    const locked = r.status !== 0 && new RegExp(`failed to remove file .*${EXE.replace(".", "\\.")}`).test(r.stderr ?? "");
    if (r.status !== 0 && !locked) throw new Error(`cargo build -p jammie-server failed (exit ${r.status}, see output above)`);
    console.log(`[e2e] server built in ${((Date.now() - started) / 1000).toFixed(1)} s`);
    if (locked) console.warn(`[e2e] target/debug/${EXE} is in use (a running server?); using the binary from cargo's build dir`);
  }
  const bin = newestServerBinary();
  if (!bin) throw new Error("no server binary under target/debug — run cargo build -p jammie-server");
  console.log(`[e2e] server binary: ${bin.path} (built ${new Date(bin.mtimeMs).toISOString()})`);
  if (process.platform !== "win32") return bin.path;
  const copy = path.join(runDir, "bin", EXE);
  fs.mkdirSync(path.dirname(copy), { recursive: true });
  fs.copyFileSync(bin.path, copy);
  return copy;
}

async function startVite(backend: string, runDir: string, pidsFile: string): Promise<{ url: string; pid: number }> {
  const port = await freePort();
  const log = fs.openSync(path.join(runDir, "vite.log"), "a");
  // The project's own vite.config.ts (proxy and all), but with a private dependency cache so this
  // server never touches node_modules/.vite of a dev server the developer is running. With the
  // cache separated, Vite's one-dev-server-per-project lock can be bypassed safely.
  const config = path.join(runDir, "vite.e2e.config.mts");
  fs.writeFileSync(
    config,
    `import base from ${JSON.stringify(pathToFileURL(path.join(WEB_DIR, "vite.config.ts")).href)};\n` +
      `export default { ...base, root: ${JSON.stringify(WEB_DIR)}, cacheDir: ${JSON.stringify(path.join(runDir, "vite-cache"))} };\n`,
  );
  const viteArgs = ["--config", config, "--port", String(port), "--strictPort", "--host", "127.0.0.1", "--bypass-lock"];
  const child = spawn(process.execPath, [path.join(WEB_DIR, "node_modules", "vite", "bin", "vite.js"), ...viteArgs], {
    cwd: WEB_DIR,
    env: { ...process.env, JAMMIE_BACKEND: backend, BROWSER: "none" },
    stdio: ["ignore", log, log],
    windowsHide: true,
  });
  fs.closeSync(log);
  recordPid(pidsFile, child.pid!, `vite ${port}`);
  const url = `http://127.0.0.1:${port}`;
  const deadline = Date.now() + 60_000;
  for (;;) {
    if (child.exitCode !== null) throw new Error(`vite exited (${child.exitCode}), see ${runDir}/vite.log`);
    try {
      const r = await fetch(`${url}/`);
      if (r.ok) break;
    } catch {
      /* not yet */
    }
    if (Date.now() > deadline) {
      killPid(child.pid!);
      throw new Error("vite dev server did not start");
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  // The proxy must reach the backend too.
  await waitForReady(url.replace(/\/$/, ""), null, 10_000).catch(() => undefined);
  return { url, pid: child.pid! };
}

export default async function globalSetup(_config: FullConfig) {
  if (!process.env.E2E_SKIP_BUILD) sh("pnpm", ["build"], WEB_DIR, "building the web client (pnpm build)");
  const runDir = newRunDir();
  const pidsFile = path.join(runDir, "pids.txt");
  fs.writeFileSync(pidsFile, "");
  console.log(`[e2e] run dir: ${runDir}`);
  const serverBin = serverBinary(runDir);

  const t0 = Date.now();
  const fixtures = generateFixtures(path.join(runDir, "fixtures"));
  console.log(`[e2e] fixtures generated in ${((Date.now() - t0) / 1000).toFixed(1)} s`);

  try {
    const shared = await startServer({ dir: path.join(runDir, "shared"), pidsFile, bin: serverBin });
    console.log(`[e2e] shared server: ${shared.url} (pid ${shared.pid})`);
    const api = await Api.login(shared.url, "e2e seed");
    await api.quietSettings();
    const job = await api.upload(filesUnder(fixtures.library));
    await api.waitJob(job, 180_000);
    await api.waitImportsIdle(180_000);
    const stats = await api.get<{ tracks: number; albums: number }>("/library/stats");
    console.log(`[e2e] seeded library: ${JSON.stringify(stats)}`);

    let dev: { url: string; pid: number } | null = null;
    if (!process.env.E2E_NO_DEV) {
      dev = await startVite(shared.url, runDir, pidsFile);
      console.log(`[e2e] vite dev server: ${dev.url} → ${shared.url}`);
    }

    saveRunState({
      runDir,
      fixturesDir: fixtures.root,
      baseURL: shared.url,
      serverPid: shared.pid,
      devURL: dev?.url ?? null,
      devPid: dev?.pid ?? null,
      pidsFile,
      serverBin,
    });
  } catch (e) {
    // Global teardown doesn't run when setup fails: stop what this run started.
    for (const pid of livePids(pidsFile)) if (isAlive(pid)) killPid(pid);
    throw e;
  }
}
