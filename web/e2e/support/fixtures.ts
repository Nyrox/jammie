// Shared test fixtures: base URL of the server under test, API client, sign-in helpers and the
// global "no uncaught page errors / console errors" check that every spec runs under.
import path from "node:path";
import { test as base, expect, type Browser, type BrowserContext, type ConsoleMessage, type Page, type TestInfo } from "@playwright/test";
import { Api } from "./api";
import { OWNER, runState } from "./env";
import { startServer, type Server, type ServerOptions } from "./server";

/**
 * Console errors that are expected and not app bugs. Keep this list short and justified.
 */
export const CONSOLE_ALLOWLIST: { re: RegExp; why: string }[] = [
  {
    // Chrome logs every non-2xx fetch as "Failed to load resource". A signed-out bootstrap
    // probes /auth/me and gets 401 by design (that is how the client learns it must show login).
    re: /Failed to load resource: the server responded with a status of 401/,
    why: "signed-out bootstrap probes /auth/me (401 by design)",
  },
];

let overrideBaseURL: string | null = null;
const apiCache = new Map<string, Promise<Api>>();

export function apiFor(baseURL: string): Promise<Api> {
  let p = apiCache.get(baseURL);
  if (!p) {
    p = Api.login(baseURL, "e2e api");
    apiCache.set(baseURL, p);
    p.catch(() => apiCache.delete(baseURL));
  }
  return p;
}

interface Collected {
  errors: string[];
}

function watch(page: Page, into: Collected, allow: RegExp | null) {
  const allowed = (text: string) => CONSOLE_ALLOWLIST.some((a) => a.re.test(text)) || !!allow?.test(text);
  page.on("pageerror", (err) => {
    const text = `${err.name}: ${err.message}`;
    if (!allowed(text)) into.errors.push(`[pageerror ${page.url()}] ${text}\n${err.stack ?? ""}`);
  });
  page.on("console", (msg: ConsoleMessage) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    if (allowed(text)) return;
    const loc = msg.location();
    into.errors.push(`[console.error ${page.url()}] ${text}${loc?.url ? ` (${loc.url}:${loc.lineNumber})` : ""}`);
  });
}

/** Watch every page of a context (also pages opened later). */
export function guardContext(context: BrowserContext, into: Collected, allow: RegExp | null) {
  for (const p of context.pages()) watch(p, into, allow);
  context.on("page", (p) => watch(p, into, allow));
}

export function assertClean(into: Collected, testInfo: TestInfo) {
  if (into.errors.length) {
    void testInfo.attach("console-errors", { body: into.errors.join("\n\n"), contentType: "text/plain" });
    throw new Error(`Uncaught page errors / console errors:\n${into.errors.join("\n")}`);
  }
}

export interface Fixtures {
  /** Extra console-error pattern allowed for one spec (`test.use({ allowConsole: /…/ })`). */
  allowConsole: RegExp | null;
  /** Collected errors for every context of the test (checked after the test). */
  consoleErrors: Collected;
  /** API client (bearer token) for the server under test. */
  api: Api;
  /** Sign the browser context in (cookie session) without going through the login form. */
  signIn: (page?: Page, deviceName?: string) => Promise<void>;
  /** Another browser context ("device") signed in to the same server, with the same error guard. */
  newDevice: (name: string) => Promise<{ context: BrowserContext; page: Page }>;
}

export const test = base.extend<Fixtures>({
  allowConsole: [null, { option: true }],
  baseURL: async ({}, use, testInfo) => {
    const s = runState();
    if (overrideBaseURL) return use(overrideBaseURL);
    if (testInfo.project.name === "dev") {
      if (!s.devURL) testInfo.skip(true, "dev server not started (E2E_NO_DEV)");
      return use(s.devURL ?? s.baseURL);
    }
    await use(s.baseURL);
  },
  consoleErrors: async ({}, use, testInfo) => {
    const c: Collected = { errors: [] };
    await use(c);
    assertClean(c, testInfo);
  },
  context: async ({ context, consoleErrors, allowConsole }, use) => {
    guardContext(context, consoleErrors, allowConsole);
    await use(context);
  },
  api: async ({}, use) => {
    // The API always talks to the backend directly (in dev mode the browser goes through Vite).
    const target = overrideBaseURL ?? runState().baseURL;
    await use(await apiFor(target));
  },
  signIn: async ({ page, baseURL }, use) => {
    await use(async (p = page, deviceName = "e2e browser") => {
      const r = await p.request.post(`${baseURL}/api/v1/auth/login`, {
        data: { username: OWNER.username, password: OWNER.password, device_name: deviceName, platform: "web" },
      });
      expect(r.status(), await r.text()).toBe(200);
    });
  },
  newDevice: async ({ browser, baseURL, consoleErrors, allowConsole }, use) => {
    const opened: BrowserContext[] = [];
    await use(async (name: string) => {
      const context = await newGuardedContext(browser, baseURL!, consoleErrors, allowConsole);
      opened.push(context);
      const page = await context.newPage();
      const r = await page.request.post(`${baseURL}/api/v1/auth/login`, {
        data: { username: OWNER.username, password: OWNER.password, device_name: name, platform: "web" },
      });
      expect(r.status(), await r.text()).toBe(200);
      return { context, page };
    });
    for (const c of opened) await c.close();
  },
});

async function newGuardedContext(browser: Browser, baseURL: string, into: Collected, allow: RegExp | null) {
  const context = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
  guardContext(context, into, allow);
  return context;
}

/**
 * Run the current spec file against its own fresh server (own data dir). Use at the top level of
 * a spec file. Returns a holder whose `server` is set once `beforeAll` ran.
 */
export function useFreshServer(name: string, opts: Omit<ServerOptions, "dir" | "pidsFile" | "bin"> = {}) {
  const holder: { server: Server | null } = { server: null };
  test.beforeAll(async () => {
    const s = runState();
    const dir = path.join(s.runDir, "servers", `${name}-${Date.now().toString(36)}`);
    holder.server = await startServer({ ...opts, dir, pidsFile: s.pidsFile, bin: s.serverBin });
    overrideBaseURL = holder.server.url;
    if (opts.owner !== false) await (await apiFor(holder.server.url)).quietSettings();
  });
  test.afterAll(async () => {
    overrideBaseURL = null;
    if (holder.server) {
      apiCache.delete(holder.server.url);
      await holder.server.stop();
    }
  });
  return holder;
}

/** Wait until the signed-in shell is rendered. */
export async function appReady(page: Page) {
  await expect(page.getByRole("navigation", { name: "Main" })).toBeVisible({ timeout: 20_000 });
}

export { expect };

/**
 * Client-side navigation (no reload), so playback keeps going: `page.goto` reloads the app,
 * and a reloaded player restores its queue paused (browsers block autoplay without a gesture).
 */
export async function navigateInApp(page: Page, to: string) {
  await page.evaluate((p) => {
    window.history.pushState({}, "", p);
    window.dispatchEvent(new PopStateEvent("popstate"));
  }, to);
  await expect(page).toHaveURL(new RegExp(`${to.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`));
}
