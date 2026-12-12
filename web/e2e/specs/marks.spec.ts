import type { Page } from "@playwright/test";
import type { Api } from "../support/api";
import { appReady, expect, test } from "../support/fixtures";

// "Your marks": tags, ratings and loved, on albums and tracks. Cleaned up afterwards.

const ALBUM = "Nordlys";
const TAGS = ["nachtmusik ñ", "日本語タグ"];
const main = (page: Page) => page.locator("#main");

test.beforeEach(async ({ signIn }) => {
  await signIn();
});

test.afterAll(async ({ api }) => {
  const tags = await api.get<{ id: string; name: string }[]>("/tags");
  for (const t of tags.filter((t) => TAGS.includes(t.name))) await api.del(`/tags/${t.id}`);
  const id = await api.albumId(ALBUM);
  const d = await api.get<{ discs: { tracks: { id: string }[] }[] }>(`/albums/${id}`);
  await api.put(`/albums/${id}/rating`, { rating: null }).catch(() => undefined);
  for (const t of d.discs.flatMap((x) => x.tracks)) {
    await api.put(`/tracks/${t.id}/rating`, { rating: null }).catch(() => undefined);
    await api.put(`/tracks/${t.id}/loved`, { loved: false }).catch(() => undefined);
  }
  await api.put(`/albums/${id}/loved`, { loved: false }).catch(() => undefined);
});

async function openAlbum(page: Page, api: Api) {
  await page.goto(`/albums/${await api.albumId(ALBUM)}`);
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: ALBUM })).toBeVisible();
}

test("tag an album, find it on the tag page and with a tag: filter", async ({ page, api }) => {
  await openAlbum(page, api);
  await main(page).getByRole("button", { name: "Add tags" }).click();
  const dialog = page.getByRole("dialog", { name: "Tags" });
  await expect(dialog).toBeVisible();
  const input = dialog.getByPlaceholder("Add a tag and press Enter");
  for (const t of TAGS) {
    await input.fill(t);
    await input.press("Enter");
    await expect(dialog.getByText(t, { exact: true })).toBeVisible();
  }
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Tags saved")).toBeVisible();

  for (const t of TAGS) await expect(main(page).getByRole("link", { name: t })).toBeVisible();
  await page.reload();
  for (const t of TAGS) await expect(main(page).getByRole("link", { name: t })).toBeVisible();
  await expect(main(page).getByRole("button", { name: "Edit tags" })).toBeVisible();

  await main(page).getByRole("link", { name: "日本語タグ" }).click();
  await expect(page).toHaveURL(/\/tags\//);
  await expect(page.getByRole("heading", { level: 1, name: "日本語タグ" })).toBeVisible();
  await expect(main(page).getByText(ALBUM, { exact: true }).first()).toBeVisible();

  // Tracks inherit their album's tags in filters (case- and accent-insensitive).
  await page.goto(`/search?q=${encodeURIComponent('tag:"NACHTMUSIK N"')}`);
  await expect(main(page).getByRole("row").filter({ hasText: "Fjord" })).toBeVisible();
  await expect(main(page).getByRole("row").filter({ hasText: "Кукушка" })).toHaveCount(0);

  // Remove one tag again.
  await page.goto(`/albums/${await api.albumId(ALBUM)}`);
  await main(page).getByRole("button", { name: "Edit tags" }).click();
  await expect(dialog).toBeVisible();
  await dialog.getByText(TAGS[0], { exact: true }).locator("..").getByRole("button", { name: "Remove" }).click();
  // It drops out of the applied chips (and shows up as a suggestion instead).
  await expect(dialog.getByText(TAGS[0], { exact: true }).locator("..").getByRole("button", { name: "Remove" })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  await expect(main(page).getByRole("link", { name: TAGS[0] })).toHaveCount(0);
  await expect(main(page).getByRole("link", { name: TAGS[1] })).toBeVisible();
});

test("rate an album and a track with mouse and keyboard", async ({ page, api }) => {
  await openAlbum(page, api);
  // The album header rating is the first slider on the page.
  const albumRating = main(page).getByRole("slider", { name: "Rating" }).first();
  await expect(albumRating).toHaveAttribute("aria-valuetext", "Unrated");
  // Left half of the fourth star = 3.5 stars.
  const star = albumRating.locator(":scope > span").nth(3);
  const box = (await star.boundingBox())!;
  await star.click({ position: { x: 2, y: box.height / 2 } });
  await expect(albumRating).toHaveAttribute("aria-valuenow", "7");
  await expect(albumRating).toHaveAttribute("aria-valuetext", "3.5 stars");
  await page.reload();
  await expect(albumRating).toHaveAttribute("aria-valuenow", "7");

  // Keyboard on the track page.
  const trackId = await api.trackId("Fjord");
  await page.goto(`/tracks/${trackId}`);
  const trackRating = main(page).getByRole("slider", { name: "Rating" }).first();
  await expect(trackRating).toHaveAttribute("aria-valuetext", "Unrated");
  await trackRating.focus();
  for (let i = 1; i <= 4; i++) {
    await trackRating.press("ArrowRight");
    await expect(trackRating).toHaveAttribute("aria-valuenow", String(i));
  }
  await trackRating.press("ArrowLeft");
  await expect(trackRating).toHaveAttribute("aria-valuetext", "1.5 stars");
  await page.reload();
  await expect(trackRating).toHaveAttribute("aria-valuenow", "3");
  const t = await api.get<{ track: { rating: number | null } }>(`/tracks/${trackId}`);
  expect(t.track.rating).toBe(3);

  await page.goto(`/search?q=${encodeURIComponent("rating:>=1*")}`);
  await expect(main(page).getByRole("row").filter({ hasText: "Fjord" })).toBeVisible();
  await expect(main(page).getByRole("row").filter({ hasText: "Aurora" })).toHaveCount(0);

  // Clear with the keyboard.
  await page.goto(`/tracks/${trackId}`);
  await trackRating.focus();
  await trackRating.press("0");
  await expect(trackRating).toHaveAttribute("aria-valuetext", "Unrated");
});

test("love a track and an album; loved state survives reload and filters", async ({ page, api }) => {
  await openAlbum(page, api);
  const header = main(page).getByRole("button", { name: "Love", exact: true }).first();
  await header.click();
  await expect(main(page).getByRole("button", { name: "Unlove" }).first()).toHaveAttribute("aria-pressed", "true");

  const row = main(page).getByRole("row").filter({ hasText: "Midnattssol" });
  await row.hover();
  await row.getByRole("button", { name: "Love", exact: true }).click();
  await expect(row.getByRole("button", { name: "Unlove" })).toHaveAttribute("aria-pressed", "true");

  await page.reload();
  await expect(main(page).getByRole("row").filter({ hasText: "Midnattssol" }).getByRole("button", { name: "Unlove" })).toBeVisible();
  const album = await api.get<{ album: { loved: boolean } }>(`/albums/${await api.albumId(ALBUM)}`);
  expect(album.album.loved).toBe(true);

  await page.goto(`/search?q=${encodeURIComponent("is:loved")}`);
  await expect(main(page).getByRole("row").filter({ hasText: "Midnattssol" })).toBeVisible();
  await expect(main(page).getByRole("row").filter({ hasText: "Aurora" })).toHaveCount(0);

  // Unlove from the track page.
  await page.goto(`/tracks/${await api.trackId("Midnattssol")}`);
  await main(page).getByRole("button", { name: "Unlove" }).first().click();
  await expect(main(page).getByRole("button", { name: "Love", exact: true }).first()).toHaveAttribute("aria-pressed", "false");
});
