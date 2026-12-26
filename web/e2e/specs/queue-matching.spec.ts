// Online songs in the queue are matched on a best-effort basis: songs the library has (from
// whichever source) are marked and shown as the library has them, the others are marked as
// online only, and their menus offer the library copy's album, details and artists, the source
// URL, and downloading from a source ranked higher in the settings.
//
// Library matching runs for real on the test server. The test server has no internet, so what
// a catalogue would say about an upload (its proper names, a higher-ranked source) is added to
// the server's answer here.
//
// SCREENSHOT_DIR=<dir> also saves screenshots of the queue and its menus there.
import { readFileSync } from "node:fs";
import path from "node:path";
import type { Page } from "@playwright/test";
import { REPO_ROOT } from "../support/env";
import { appReady, expect, test } from "../support/fixtures";

const BACKGROUND = readFileSync(path.join(REPO_ROOT, "extensions", "play-from-youtube", "background.js"), "utf8");
const DELIVER = (() => {
  const start = BACKGROUND.indexOf("function deliver(");
  const end = BACKGROUND.indexOf("\n}\n", start);
  return BACKGROUND.slice(start, end + 2);
})();

const queue = (page: Page) => page.getByRole("complementary", { name: "Queue" });
const row = (page: Page, text: string) => queue(page).locator("li").filter({ hasText: text });
const navItems = async (page: Page) =>
  (await page.getByRole("menu").getByRole("menuitem").allInnerTexts()).map((t) => t.trim()).filter((t) => t.startsWith("Go to "));
const shot = async (page: Page, name: string, clip?: { x: number; y: number; width: number; height: number }) => {
  const dir = process.env.SCREENSHOT_DIR;
  if (dir) await page.screenshot({ path: path.join(dir, `${name}.png`), ...(clip ? { clip } : {}) });
};

// Video lookups answer 404 (the page's names are used) and thumbnails can't be fetched (502).
test.use({ allowConsole: /status of (404|502)/ });

test.setTimeout(150_000);

test("queued online songs are matched with the library and can be downloaded from the preferred source", async ({ page, signIn }) => {
  await signIn(page, "e2e queue matching");
  await page.route("**/api/v1/remote/youtube/tracks/**", (route) => route.fulfill({ status: 404, json: { error: { code: "not_found", message: "youtube video" } } }));
  await page.route("https://www.youtube.com/**", (route) => route.fulfill({ contentType: "text/javascript", body: "" }));
  // What a catalogue and Bandcamp would say about one upload (no internet on the test server).
  // The quick pass (library only) goes through untouched.
  let fullyMatched = 0;
  await page.route("**/api/v1/remote/match", async (route) => {
    const res = await route.fetch();
    const body = (await res.json()) as { track: Record<string, unknown>; library: unknown; preferred: unknown }[];
    if ((route.request().postDataJSON() as { local?: boolean }).local) return route.fulfill({ response: res, json: body });
    for (const m of body) {
      if (m.track.id !== "ccccccccccc") continue;
      Object.assign(m.track, { title: "Glass Houses", artist: "Nova Lights", artists: ["Nova Lights"], album: "Afterglow", year: 2024 });
      m.preferred = { ...m.track, provider: "bandcamp", id: "https://novalights.bandcamp.com/track/glass-houses", url: "https://novalights.bandcamp.com/track/glass-houses" };
    }
    fullyMatched += body.length;
    await route.fulfill({ response: res, json: body });
  });

  await page.goto("/");
  await appReady(page);
  const payload = {
    nonce: "e2e-match",
    start: 0,
    items: [
      // The library has this from an upload of files; here it's the artist's VEVO video.
      { id: "aaaaaaaaaaa", title: "Céline Dröme - Renaissance (Official Video)", artist: "CélineDrömeVEVO" },
      // And this, as an auto-generated "Topic" upload.
      { id: "bbbbbbbbbbb", title: "Aurora", artist: "Ábel Ørsted - Topic" },
      { id: "ccccccccccc", title: "Nova Lights - Glass Houses (Official Video)", artist: "NovaLightsVEVO" },
      { id: "ddddddddddd", title: "Late night drive", artist: "Some Channel" },
    ],
  };
  expect(await page.evaluate(`(${DELIVER})(${JSON.stringify(payload)}, 20000)`)).toBe(true);
  await expect(page.getByText("Playing 4 songs from YouTube")).toBeVisible();
  await page.locator("footer").getByRole("button", { name: "Queue" }).click();
  await expect(queue(page)).toBeVisible();

  // In the library (from another source): marked at once (the quick pass), and shown as the library has it.
  await expect(row(page, "Renaissance").getByRole("img", { name: "In your library" })).toBeVisible();
  await expect(row(page, "Renaissance")).not.toContainText("Official Video");
  await expect(row(page, "Aurora").getByRole("img", { name: "In your library" })).toBeVisible();
  await expect(row(page, "Aurora")).toContainText("Ábel Ørsted");
  // The player shows it that way too.
  await expect(page.locator("footer").getByText("Renaissance", { exact: true })).toBeVisible();
  await expect(page.locator("footer").getByText("Céline Dröme", { exact: true })).toBeVisible();
  // Not in the library: marked so, with the catalogue's names for the upload once fully matched
  // (the offline test server's provider lookups take a while to give up).
  await expect.poll(() => fullyMatched, { timeout: 75_000 }).toBe(4);
  await expect(row(page, "Glass Houses").getByRole("img", { name: "Not in your library" })).toBeVisible();
  await expect(row(page, "Late night drive").getByRole("img", { name: "Not in your library" })).toBeVisible();
  const panel = await queue(page).boundingBox();
  await shot(page, "queue", panel ?? undefined);

  // A song the library has: its album, details and artist are the library's; the source URL is the video's.
  await row(page, "Renaissance").click({ button: "right" });
  const menu = page.getByRole("menu");
  // Song, album, artist, in that order.
  await expect.poll(() => navItems(page)).toEqual(["Go to song", "Go to album", "Go to artist"]);
  await expect(menu.getByRole("menuitem", { name: "Copy source URL" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /Download/ })).toHaveCount(0);
  await shot(page, "menu-in-library");
  await menu.getByRole("menuitem", { name: "Go to song" }).click();
  await expect(page).toHaveURL(/\/tracks\//);
  await expect(page.getByRole("heading", { name: "Renaissance" })).toBeVisible();

  // A song only online, that Bandcamp (ranked higher) has too.
  await row(page, "Glass Houses").click({ button: "right" });
  // Each download shows its source's badge.
  await expect(menu.getByRole("menuitem", { name: /Download to library/ }).getByTitle("YouTube")).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /Download from preferred source/ }).getByTitle("Bandcamp")).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Copy source URL" })).toBeVisible();
  // Not in the library: no song page, the album and artist are looked up online.
  await expect.poll(() => navItems(page)).toEqual(["Go to album", "Go to artist"]);
  await shot(page, "menu-online");
  await page.keyboard.press("Escape");

  // Only online, and no other source has it: just the one download.
  await row(page, "Late night drive").click({ button: "right" });
  await expect(menu.getByRole("menuitem", { name: /Download to library/ })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: /Download from preferred source/ })).toHaveCount(0);
  await page.keyboard.press("Escape");
});
