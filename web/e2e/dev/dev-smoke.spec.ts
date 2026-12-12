import type { Page, WebSocket } from "@playwright/test";
import { OWNER, runState } from "../support/env";
import { appReady, expect, test } from "../support/fixtures";
import { connectJellyfinWithPassword, startJellyfinMock, type JellyfinMock } from "../support/jellyfin-mock";
import { LIBRARY, fixturePaths } from "../support/media";

// Dev mode: the app is served by Vite, which proxies /api to the backend (JAMMIE_BACKEND).
// Every request is same-origin for the browser; the backend must accept the proxied
// Origin/Host for cookie-authenticated mutations and the websocket upgrade.

async function uiLogin(page: Page) {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sign in to Jammie" })).toBeVisible();
  await page.getByLabel("Username").fill(OWNER.username);
  await page.getByLabel("Password").fill(OWNER.password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await appReady(page);
}

test("sign in through the dev proxy", async ({ page }) => {
  await uiLogin(page);
  await page.reload();
  await appReady(page);
  await page.goto("/albums");
  await expect(page.getByRole("heading", { level: 1, name: "Albums" })).toBeVisible();
  await expect(page.locator("#main").getByText("Nordlys", { exact: true }).first()).toBeVisible();
});

test("the websocket connects through the dev proxy", async ({ page }) => {
  const opened = new Promise<WebSocket>((resolve) => {
    page.on("websocket", (ws) => {
      if (!ws.url().includes("/api/v1/ws")) return;
      // The client sends its playback state as soon as the socket opens.
      ws.once("framesent", () => resolve(ws));
    });
  });
  await uiLogin(page);
  const ws = await opened;
  expect(ws.isClosed()).toBe(false);
});

test("a cookie-authenticated mutation (create a playlist) works", async ({ page, api }) => {
  const name = `Dev proxy ✓ ${Date.now()}`;
  await uiLogin(page);
  await page.goto("/playlists");
  await page.getByRole("button", { name: "New playlist" }).click();
  const dialog = page.getByRole("dialog", { name: "New playlist" });
  await dialog.getByLabel("Name").fill(name);
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(page).toHaveURL(/\/playlists\/[^/]+$/);
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  const id = page.url().split("/").pop()!;
  await api.del(`/playlists/${id}`);
});

test.describe("Jellyfin", () => {
  let jf: JellyfinMock;
  test.beforeAll(async () => {
    const fx = fixturePaths(runState().fixturesDir);
    jf = await startJellyfinMock({ libraryDir: fx.library, albums: LIBRARY.filter((a) => a.key === "nordlys") });
  });
  test.afterAll(async () => {
    await jf?.close();
  });

  test("the Jellyfin connect call goes through", async ({ page }) => {
    await uiLogin(page);
    await page.goto("/import");
    await connectJellyfinWithPassword(page, jf.url, jf.user.name, jf.user.password);
    await expect(page.getByText("Mock Jellyfin Ünïcode")).toBeVisible();
    expect(jf.requests.some((r) => r.path === "/Users/AuthenticateByName")).toBe(true);
  });
});
