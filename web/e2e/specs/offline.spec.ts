import type { Page } from "@playwright/test";
import { expectAudioAdvancing, instrumentAudio } from "../support/audio";
import { appReady, expect, test } from "../support/fixtures";

// Pin an album for offline listening, see it under Downloads, then go offline and play it.

const ALBUM = "Café Ümlaut";
const main = (page: Page) => page.locator("#main");

// The test cuts the network on purpose: failed requests and websocket reconnects while offline
// are expected console noise.
test.use({ allowConsole: /ERR_INTERNET_DISCONNECTED|WebSocket connection to .* failed/ });

test("pin an album, find it on Downloads, play it offline", async ({ page, context, signIn, api }) => {
  await instrumentAudio(page);
  await signIn(page, "e2e offline");
  const id = await api.albumId(ALBUM);
  await page.goto(`/albums/${id}`);
  await appReady(page);
  await main(page).getByRole("button", { name: "Download for offline" }).click();
  await expect(main(page).getByRole("button", { name: "Downloaded (3/3) — remove" })).toBeVisible({ timeout: 60_000 });
  // Each row is marked as downloaded.
  await expect(main(page).getByRole("row").getByLabel("Downloaded")).toHaveCount(3);

  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: /^Downloads/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Downloads" })).toBeVisible();
  const pinned = main(page).locator("section").filter({ has: page.getByRole("heading", { name: "Pinned" }) });
  await expect(pinned.getByRole("link", { name: ALBUM })).toBeVisible();
  await expect(main(page).getByText("Tracks on this device").locator("..")).toContainText("3");

  // Go offline: the app says so and still plays the pinned album from local storage.
  await context.setOffline(true);
  await expect(page.getByRole("status").filter({ hasText: "You're offline" })).toBeVisible();
  await pinned.getByRole("link", { name: ALBUM }).click();
  await expect(page.getByRole("heading", { level: 1, name: ALBUM })).toBeVisible();
  await main(page).getByRole("button", { name: "Play", exact: true }).click();
  await expectAudioAdvancing(page);
  await page.locator("footer").getByRole("button", { name: "Pause" }).click();

  // Back online; unpin.
  await context.setOffline(false);
  await expect(page.getByRole("status").filter({ hasText: "You're offline" })).toBeHidden({ timeout: 30_000 });
  await main(page).getByRole("button", { name: "Downloaded (3/3) — remove" }).click();
  await expect(main(page).getByRole("button", { name: "Download for offline" })).toBeVisible();
});
