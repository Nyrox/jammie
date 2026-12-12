// Stops every process the suite started (by PID, from the run's pids file) and removes the run dir.
import fs from "node:fs";
import { livePids, runState } from "./support/env";
import { isAlive, killPid } from "./support/server";

export default async function globalTeardown() {
  let state;
  try {
    state = runState();
  } catch {
    return; // setup failed before anything started
  }
  const pids = livePids(state.pidsFile);
  for (const pid of new Set([state.serverPid, ...(state.devPid ? [state.devPid] : []), ...pids])) {
    if (isAlive(pid)) killPid(pid);
  }
  if (process.env.E2E_KEEP) {
    console.log(`[e2e] kept run dir ${state.runDir}`);
    return;
  }
  // Windows may hold file handles for a moment after the processes exit.
  for (let i = 0; i < 10; i++) {
    try {
      fs.rmSync(state.runDir, { recursive: true, force: true });
      return;
    } catch {
      await new Promise((r) => setTimeout(r, 500));
    }
  }
  console.warn(`[e2e] could not remove ${state.runDir}`);
}
