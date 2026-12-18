import { appReady, expect, test } from "../support/fixtures";
import type { Api } from "../support/api";

interface Named {
  id: string;
}
async function albumId(api: Api, title: string): Promise<string> {
  const page = await api.get<{ items: (Named & { title: string })[] }>("/albums", { limit: 200 });
  const a = page.items.find((x) => x.title === title);
  if (!a) throw new Error(`album ${title} not in library: ${page.items.map((x) => x.title).join(", ")}`);
  return a.id;
}
async function artistId(api: Api, name: string): Promise<string> {
  const page = await api.get<{ items: (Named & { name: string })[] }>("/artists", { limit: 200 });
  const a = page.items.find((x) => x.name === name);
  if (!a) throw new Error(`artist ${name} not in library: ${page.items.map((x) => x.name).join(", ")}`);
  return a.id;
}

const main = (page: import("@playwright/test").Page) => page.locator("#main");
/** Artist cards link both the picture and the name; the name link is the one with text. */
const artistLink = (page: import("@playwright/test").Page, name: string) =>
  main(page).locator("a.font-semibold[href^='/artists/']").getByText(name, { exact: true });

test.beforeEach(async ({ signIn }) => {
  await signIn();
});

test("artists list, A–Z bar and sorting", async ({ page }) => {
  await page.goto("/artists");
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Artists" })).toBeVisible();
  for (const name of ["宇多田ヒカリ", "Кино Звёзды", "Céline Dröme", "Ábel Ørsted", "Zebra Ångström"]) {
    await expect(artistLink(page, name), name).toBeVisible();
  }

  // A–Z: letters without artists are disabled; picking one filters the grid.
  const bar = page.getByRole("navigation", { name: "Jump to letter" });
  await expect(bar.getByRole("button", { name: "Z", exact: true })).toBeEnabled();
  await expect(bar.getByRole("button", { name: "Q", exact: true })).toBeDisabled();
  await bar.getByRole("button", { name: "Z", exact: true }).click();
  await expect(artistLink(page, "Zebra Ångström")).toBeVisible();
  await expect(artistLink(page, "Céline Dröme")).toHaveCount(0);
  // Accented initials file under their base letter (Ábel → A, Céline → C).
  await bar.getByRole("button", { name: "A", exact: true }).click();
  await expect(artistLink(page, "Ábel Ørsted")).toBeVisible();
  await expect(artistLink(page, "Zebra Ångström")).toHaveCount(0);
  await bar.getByRole("button", { name: "All", exact: true }).click();
  await expect(artistLink(page, "Zebra Ångström")).toBeVisible();

  // Sort by name descending: Zebra comes before Ábel.
  await page.getByRole("button", { name: "Ascending" }).click();
  await expect(page.getByRole("button", { name: "Descending" })).toBeVisible();
  const names = main(page).locator("a.font-semibold[href^='/artists/']");
  await expect(names.first()).toBeVisible();
  const order = await names.allInnerTexts();
  expect(order.indexOf("Zebra Ångström")).toBeGreaterThanOrEqual(0);
  expect(order.indexOf("Zebra Ångström")).toBeLessThan(order.indexOf("Ábel Ørsted"));
});

test("albums list: sort by year, filter, list view", async ({ page }) => {
  await page.goto("/albums");
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Albums" })).toBeVisible();
  await expect(page.getByText("6 albums")).toBeVisible();

  await page.getByRole("combobox", { name: "Sort by" }).selectOption("year");
  const titles = main(page).locator("a.font-semibold[href^='/albums/']");
  await expect(titles.first()).toHaveText("Группа крови");
  const order = await titles.allInnerTexts();
  expect(order).toEqual(["Группа крови", "Nordlys", "夜明けのうた", "Café Ümlaut", "Ünïcode Hits Vol. 1", "Second Souffle"]);

  await page.getByRole("button", { name: "Ascending" }).click();
  await expect(titles.first()).toHaveText("Second Souffle");

  // Query-language filter.
  await page.getByRole("button", { name: "Filter" }).click();
  await page.getByRole("textbox", { name: "Filter" }).fill("year:2020..2023");
  await expect(titles).toHaveCount(3);
  await expect(titles.filter({ hasText: "Группа крови" })).toHaveCount(0);
  await page.getByRole("button", { name: "Clear filter" }).click();
  await expect(titles).toHaveCount(6);

  // List view shows the same albums as rows.
  await page.getByRole("button", { name: "List view" }).click();
  await expect(main(page).getByRole("link", { name: "夜明けのうた" })).toBeVisible();
  await page.getByRole("button", { name: "Grid view" }).click();
});

test("songs list shows every track with credits", async ({ page }) => {
  await page.goto("/songs");
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Songs" })).toBeVisible();
  await expect(page.getByText("19 songs")).toBeVisible();
  const rows = main(page).getByRole("row");
  await expect(rows.filter({ hasText: "Кукушка" })).toContainText("Земфира");
  await expect(rows.filter({ hasText: "桜吹雪" })).toBeVisible();
});

test("album page: multi-disc, featured artist, cover, other albums", async ({ page, api }) => {
  const id = await albumId(api, "夜明けのうた");
  await page.goto(`/albums/${id}`);
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "夜明けのうた" })).toBeVisible();
  await expect(main(page).getByRole("link", { name: "宇多田ヒカリ" }).first()).toBeVisible();
  await expect(page.getByRole("heading", { name: "Disc 1" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Disc 2" })).toBeVisible();
  await expect(main(page).getByRole("row")).toHaveCount(4);
  // Unicode titles survive intact (a "feat." in the title stays in the title; the artist is credited too).
  const feat = main(page).getByRole("row").filter({ hasText: "桜吹雪" });
  await expect(feat).toContainText("桜吹雪 (feat. Björk Guðmundsdóttir)");
  // Embedded cover art was extracted.
  const cover = page.getByRole("button", { name: "Change cover" }).locator("img");
  await expect(cover).toHaveAttribute("src", /\/media\/art\//);
  await expect.poll(() => cover.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0);

  // Another artist with two albums: "More by" lists the other one.
  const cafe = await albumId(api, "Café Ümlaut");
  await page.goto(`/albums/${cafe}`);
  await expect(page.getByRole("heading", { level: 1, name: "Café Ümlaut" })).toBeVisible();
  const more = page.locator("section").filter({ has: page.getByRole("heading", { name: "More by Céline Dröme" }) });
  await expect(more.getByRole("link", { name: "Second Souffle" }).first()).toBeVisible();
  await more.getByRole("link", { name: "Second Souffle" }).first().click();
  await expect(page.getByRole("heading", { level: 1, name: "Second Souffle" })).toBeVisible();
});

test("compilation album credits every artist", async ({ page, api }) => {
  const id = await albumId(api, "Ünïcode Hits Vol. 1");
  await page.goto(`/albums/${id}`);
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Ünïcode Hits Vol. 1" })).toBeVisible();
  const rows = main(page).getByRole("row");
  await expect(rows).toHaveCount(4);
  await expect(rows.filter({ hasText: "Ånglamark" })).toContainText("Zebra Ångström");
  await expect(rows.filter({ hasText: "Северный ветер" })).toContainText("Кино Звёзды");
  await expect(rows.filter({ hasText: "風の詩" })).toContainText("宇多田ヒカリ");
});

test("artist page: albums, appears on, similar artists, about", async ({ page, api }) => {
  const id = await artistId(api, "Céline Dröme");
  await page.goto(`/artists/${id}`);
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Céline Dröme" })).toBeVisible();
  await expect(page.getByText(/2 albums/)).toBeVisible();
  await expect(main(page).getByRole("link", { name: "Café Ümlaut" }).first()).toBeVisible();
  await expect(main(page).getByRole("link", { name: "Second Souffle" }).first()).toBeVisible();
  const appears = page.locator("section").filter({ has: page.getByRole("heading", { name: "Appears on" }) });
  await expect(appears.getByRole("link", { name: "Ünïcode Hits Vol. 1" }).first()).toBeVisible();

  await page.getByRole("tab", { name: "Similar artists" }).click();
  await expect(page.getByRole("heading", { name: "In your library", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "About" }).click();
  await expect(page.getByRole("tab", { name: "About" })).toHaveAttribute("aria-selected", "true");
  await page.getByRole("tab", { name: "Overview" }).click();
  await expect(main(page).getByRole("link", { name: "Café Ümlaut" }).first()).toBeVisible();
});

test("track page: details and sources table", async ({ page, api }) => {
  const tracks = await api.get<{ items: { id: string; title: string }[] }>("/tracks", { limit: 200 });
  const t = tracks.items.find((x) => x.title === "Кукушка")!;
  await page.goto(`/tracks/${t.id}`);
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Кукушка" })).toBeVisible();
  await expect(main(page).getByRole("link", { name: "Земфира" }).first()).toBeVisible();
  const sources = page.locator("section").filter({ has: page.getByRole("heading", { name: "Sources" }) });
  await expect(sources.getByRole("columnheader", { name: "Format" })).toBeVisible();
  const rows = sources.locator("tbody tr");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText(/mp3/i);
  // Album link leads back to the album.
  await main(page).getByRole("link", { name: "Группа крови" }).first().click();
  await expect(page.getByRole("heading", { level: 1, name: "Группа крови" })).toBeVisible();
});

// A "feat." in a title ("Song (feat. B)" with artist "A") credits B as a featured artist; the
// title keeps its text.
test("a featured artist named in the title is credited", async ({ api }) => {
  const artists = await api.get<{ items: { name: string }[] }>("/artists", { limit: 200 });
  expect(artists.items.map((a) => a.name)).toContain("Björk Guðmundsdóttir");
});
