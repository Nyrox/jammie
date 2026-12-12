import type { Page } from "@playwright/test";
import { activeAudio, expectAudioAdvancing, instrumentAudio } from "../support/audio";
import type { Api } from "../support/api";
import { appReady, expect, navigateInApp, test } from "../support/fixtures";

async function albumId(api: Api, title: string): Promise<string> {
  const page = await api.get<{ items: { id: string; title: string }[] }>("/albums", { limit: 200 });
  return page.items.find((x) => x.title === title)!.id;
}

const bar = (page: Page) => page.locator("footer");
const nowPlaying = (page: Page) => bar(page).locator("a.font-semibold, span.font-semibold").first();
const queue = (page: Page) => page.getByRole("complementary", { name: "Queue" });

test.beforeEach(async ({ page, signIn }) => {
  await instrumentAudio(page);
  await signIn(page, "e2e playback");
});

test("play an album: audio really plays, next and previous", async ({ page, api }) => {
  await page.goto(`/albums/${await albumId(api, "Nordlys")}`);
  await appReady(page);
  await page.locator("#main").getByRole("button", { name: "Play", exact: true }).click();
  await expect(nowPlaying(page)).toHaveText("Aurora");
  await expectAudioAdvancing(page);
  const first = (await activeAudio(page))!.src;

  await bar(page).getByRole("button", { name: "Next" }).click();
  await expect(nowPlaying(page)).toHaveText("Fjord");
  await expectAudioAdvancing(page);
  expect((await activeAudio(page))!.src).not.toBe(first);

  // Within the first seconds "previous" goes back a track (later it restarts the current one).
  await bar(page).getByRole("button", { name: "Previous" }).click();
  await expect(nowPlaying(page)).toHaveText("Aurora");
  await expectAudioAdvancing(page);

  // Pause / resume from the player bar.
  await bar(page).getByRole("button", { name: "Pause" }).click();
  await expect.poll(async () => (await activeAudio(page))?.paused).toBe(true);
  await bar(page).getByRole("button", { name: "Play", exact: true }).click();
  await expectAudioAdvancing(page);
});

test("every fixture format plays (FLAC, Opus, Vorbis, MP3, AAC via transcode)", async ({ page, api }) => {
  for (const title of ["夜明けのうた", "Café Ümlaut", "Second Souffle", "Группа крови", "Ünïcode Hits Vol. 1"]) {
    await page.goto(`/albums/${await albumId(api, title)}`);
    await expect(page.getByRole("heading", { level: 1, name: title })).toBeVisible();
    await page.locator("#main").getByRole("button", { name: "Play", exact: true }).click();
    await expectAudioAdvancing(page, 0.4);
  }
});

test("queue: play next, add to end, reorder view, shuffle and repeat", async ({ page, api }) => {
  await page.goto(`/albums/${await albumId(api, "Nordlys")}`);
  await appReady(page);
  await page.locator("#main").getByRole("button", { name: "Play", exact: true }).click();
  await expect(nowPlaying(page)).toHaveText("Aurora");

  await bar(page).getByRole("button", { name: "Queue" }).click();
  await expect(queue(page)).toBeVisible();
  await expect(queue(page).getByText(/Up next · 2/)).toBeVisible();
  // Tracks are 8 s long: pause so Aurora stays current while the queue is edited.
  await bar(page).getByRole("button", { name: "Pause" }).click();

  // Add one track to the front and one to the back of the queue from another album.
  await navigateInApp(page, `/albums/${await albumId(api, "Группа крови")}`);
  await expect(page.getByRole("heading", { level: 1, name: "Группа крови" })).toBeVisible();
  const rows = page.locator("#main").getByRole("row");
  await rows.filter({ hasText: "Кукушка" }).hover();
  await rows.filter({ hasText: "Кукушка" }).getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Play next" }).click();
  await rows.filter({ hasText: "Пачка сигарет" }).hover();
  await rows.filter({ hasText: "Пачка сигарет" }).getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Add to queue" }).click();

  const nextSection = queue(page).locator("ul").filter({ hasText: "Кукушка" });
  await expect(queue(page).getByRole("heading", { name: "Next in queue" })).toBeVisible();
  await expect(nextSection).toBeVisible();
  const upcoming = queue(page).locator("li");
  const titles = async () => (await upcoming.allInnerTexts()).map((t) => t.split("\n")[0].trim());
  await expect.poll(titles).toEqual(["Aurora", "Кукушка", "Fjord", "Midnattssol", "Пачка сигарет"]);

  // Next plays the "play next" track before the rest of the album.
  await bar(page).getByRole("button", { name: "Next" }).click();
  await expect(nowPlaying(page)).toHaveText("Кукушка");
  await bar(page).getByRole("button", { name: "Play", exact: true }).click();
  await expectAudioAdvancing(page);

  // Shuffle keeps the current track and reorders what's left; turning it off restores order.
  await bar(page).getByRole("button", { name: "Shuffle off" }).click();
  await expect(bar(page).getByRole("button", { name: "Shuffle on" })).toBeVisible();
  await expect(nowPlaying(page)).toHaveText("Кукушка");
  await bar(page).getByRole("button", { name: "Shuffle on" }).click();
  await expect(bar(page).getByRole("button", { name: "Shuffle off" })).toBeVisible();

  // Repeat cycles off → all → one; "repeat one" restarts the same track on next track end.
  await bar(page).getByRole("button", { name: "Repeat off" }).click();
  await expect(bar(page).getByRole("button", { name: "Repeat all" })).toBeVisible();
  await bar(page).getByRole("button", { name: "Repeat all" }).click();
  await expect(bar(page).getByRole("button", { name: "Repeat one" })).toBeVisible();
  await expect.poll(async () => (await activeAudio(page))?.currentTime ?? 0, { timeout: 20_000 }).toBeGreaterThan(6.5);
  await expect.poll(async () => (await activeAudio(page))?.currentTime ?? 99, { timeout: 15_000 }).toBeLessThan(3);
  await expect(nowPlaying(page)).toHaveText("Кукушка");
  await bar(page).getByRole("button", { name: "Repeat one" }).click();
  await expect(bar(page).getByRole("button", { name: "Repeat off" })).toBeVisible();

  // Remove an upcoming entry.
  const last = queue(page).locator("li").filter({ hasText: "Пачка сигарет" });
  await last.hover();
  await last.getByRole("button", { name: "Remove from queue" }).click();
  await expect(queue(page).locator("li").filter({ hasText: "Пачка сигарет" })).toHaveCount(0);
});

test("finished plays are recorded in History and Stats", async ({ page, api }) => {
  const before = (await api.get<{ items: unknown[] }>("/plays", { limit: 200 })).items.length;
  await page.goto(`/albums/${await albumId(api, "Café Ümlaut")}`);
  await appReady(page);
  await page.locator("#main").getByRole("button", { name: "Play", exact: true }).click();
  await expect(nowPlaying(page)).toHaveText("Été Indien");
  // Let the first track end by itself; the second one starts automatically.
  await expect(nowPlaying(page)).toHaveText("Naïve Señorita", { timeout: 30_000 });
  await expectAudioAdvancing(page);
  await bar(page).getByRole("button", { name: "Pause" }).click();

  await expect.poll(async () => (await api.get<{ items: unknown[] }>("/plays", { limit: 200 })).items.length, { timeout: 30_000 }).toBeGreaterThan(before);

  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "History" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "History" })).toBeVisible();
  await expect(page.locator("#main").getByText("Été Indien").first()).toBeVisible();

  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Stats" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Stats" })).toBeVisible();
  await expect(page.locator("#main").getByText("Été Indien").first()).toBeVisible();
});
