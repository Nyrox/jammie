// The "play from YouTube" extension (extensions/play-from-youtube) hands songs to an open Jammie
// tab: its background script runs `deliver` in the tab, which posts the video ids to the page
// until the app answers. This runs that same function against the real app.
import { readFileSync } from "node:fs";
import path from "node:path";
import type { Page } from "@playwright/test";
import { REPO_ROOT } from "../support/env";
import { appReady, expect, test } from "../support/fixtures";

const BACKGROUND = readFileSync(path.join(REPO_ROOT, "extensions", "play-from-youtube", "background.js"), "utf8");
const DELIVER = (() => {
  const start = BACKGROUND.indexOf("function deliver(");
  const end = BACKGROUND.indexOf("\n}\n", start);
  if (start < 0 || end < 0) throw new Error("deliver() not found in the extension's background.js");
  return BACKGROUND.slice(start, end + 2);
})();

const queue = (page: Page) => page.getByRole("complementary", { name: "Queue" });

const ytmTrack = (id: string, title: string) => ({
  provider: "youtube",
  id,
  url: `https://music.youtube.com/watch?v=${id}`,
  title,
  artist: "Handoff Artist",
  artists: ["Handoff Artist"],
  album: null,
  album_id: null,
  duration_ms: 200_000,
  artwork_url: null,
  isrc: null,
  track_number: null,
  disc_number: null,
  year: null,
  streamable: true,
  library_track_id: null,
});

// A video YouTube Music doesn't know answers 404 (the page's own name for it is used), and its
// YouTube thumbnail can't be fetched from the test server (502).
test.use({ allowConsole: /status of (404|502)/ });

test("songs from YouTube replace the queue, starting at the one that was playing", async ({ page, signIn }) => {
  await signIn(page, "e2e youtube handoff");
  await page.route("**/api/v1/remote/youtube/tracks/**", (route) => {
    const id = decodeURIComponent(new URL(route.request().url()).pathname.split("/").pop()!);
    const known: Record<string, string> = { aaaaaaaaaaa: "First Song", ccccccccccc: "Third Song" };
    return known[id]
      ? route.fulfill({ json: ytmTrack(id, known[id]) })
      : route.fulfill({ status: 404, json: { error: { code: "not_found", message: "youtube video" } } });
  });
  // Keep YouTube's player out of the test: the queue is what's checked.
  await page.route("https://www.youtube.com/**", (route) => route.fulfill({ contentType: "text/javascript", body: "" }));

  // Sent while the app is still starting: it's retried until the app takes it.
  await page.goto("/", { waitUntil: "commit" });
  const payload = {
    nonce: "e2e-1",
    start: 1,
    items: [{ id: "aaaaaaaaaaa" }, { id: "bbbbbbbbbbb", title: "Second Song (Official Video)", artist: "Page Band - Topic" }, { id: "ccccccccccc" }],
  };
  const taken = await page.evaluate(`(${DELIVER})(${JSON.stringify(payload)}, 20000)`);
  expect(taken).toBe(true);
  await appReady(page);
  await expect(page.getByText("Playing 3 songs from YouTube")).toBeVisible();

  await page.locator("footer").getByRole("button", { name: "Queue" }).click();
  await expect(queue(page)).toBeVisible();
  // The first is behind the one playing (the queue's history); the third is up next.
  await expect(queue(page).getByText("Second Song (Official Video)")).toBeVisible();
  await expect(queue(page).getByText("Third Song")).toBeVisible();
  await queue(page).getByRole("button", { name: "Show previously played" }).click();
  await expect(queue(page).getByText("First Song")).toBeVisible();
  // Now playing: the second, with the "- Topic" channel turned back into the artist's name.
  await expect(page.locator("footer").getByText("Second Song (Official Video)")).toBeVisible();
  await expect(page.locator("footer").getByText("Page Band", { exact: true })).toBeVisible();

  // The same hand-off again (the extension retries) doesn't restart anything.
  expect(await page.evaluate(`(${DELIVER})(${JSON.stringify(payload)}, 5000)`)).toBe(true);
  await expect(page.getByText("Playing 3 songs from YouTube")).toHaveCount(1);
});
