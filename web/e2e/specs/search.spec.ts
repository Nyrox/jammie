import type { Page } from "@playwright/test";
import { appReady, expect, test } from "../support/fixtures";

const main = (page: Page) => page.locator("#main");
const section = (page: Page, title: string) => main(page).locator("section").filter({ has: page.getByRole("heading", { name: title, exact: true }) });

async function search(page: Page, q: string) {
  await page.goto(`/search?q=${encodeURIComponent(q)}`);
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Search" })).toBeVisible();
}

test.beforeEach(async ({ signIn }) => {
  await signIn();
});

test("partial words find songs, artists and albums", async ({ page }) => {
  await search(page, "Звез");
  await expect(section(page, "Songs").getByRole("row").filter({ hasText: "Звезда по имени Солнце" })).toBeVisible();
  await expect(section(page, "Artists").getByRole("link", { name: "Кино Звёзды", exact: true }).last()).toBeVisible();

  await search(page, "souff");
  await expect(section(page, "Albums").getByRole("link", { name: "Second Souffle", exact: true }).first()).toBeVisible();
});

test("non-Latin scripts and diacritic-insensitive matching", async ({ page }) => {
  await search(page, "夜明け");
  await expect(section(page, "Albums").getByRole("link", { name: "夜明けのうた", exact: true }).first()).toBeVisible();
  await expect(section(page, "Songs").getByRole("row").filter({ hasText: "夜明け" }).first()).toBeVisible();

  // Typed without accents.
  await search(page, "celine drome");
  await expect(section(page, "Artists").getByRole("link", { name: "Céline Dröme", exact: true }).last()).toBeVisible();
  await search(page, "ete indien");
  await expect(section(page, "Songs").getByRole("row").filter({ hasText: "Été Indien" })).toBeVisible();
  await search(page, "angstrom");
  await expect(section(page, "Artists").getByRole("link", { name: "Zebra Ångström", exact: true }).last()).toBeVisible();
  // Folded the other way too: ё ≈ е.
  await search(page, "звезды");
  await expect(section(page, "Artists").getByRole("link", { name: "Кино Звёзды", exact: true }).last()).toBeVisible();
});

test("filters and the 'understood as' chips", async ({ page }) => {
  await search(page, "artist:céline");
  await expect(main(page).getByText("Understood as:")).toBeVisible();
  const chip = main(page).getByText("artist:céline", { exact: true });
  await expect(chip).toBeVisible();
  const songs = section(page, "Songs").getByRole("row");
  await expect(songs.filter({ hasText: "Été Indien" })).toBeVisible();
  await expect(songs.filter({ hasText: "Кукушка" })).toHaveCount(0);

  await search(page, "year:1988");
  await expect(main(page).getByText("year:1988", { exact: true })).toBeVisible();
  const y = section(page, "Songs").getByRole("row");
  await expect(y).toHaveCount(3);
  await expect(y.filter({ hasText: "Кукушка" })).toBeVisible();

  await search(page, "genre:chanson");
  await expect(main(page).getByText(/^genre:chanson$/i)).toBeVisible();
  const g = section(page, "Songs").getByRole("row");
  await expect(g.filter({ hasText: "Renaissance" })).toBeVisible();
  await expect(g.filter({ hasText: "Aurora" })).toHaveCount(0);

  // Words + filter; removing the chip widens the search again.
  await search(page, "noire artist:céline");
  await expect(main(page).getByText("words: noire")).toBeVisible();
  await expect(section(page, "Songs").getByRole("row")).toHaveCount(1);
  await main(page).locator("span", { hasText: /^artist:céline/ }).getByRole("button", { name: "Remove" }).click();
  await expect(page).toHaveURL(/q=noire$/);
  await expect(main(page).getByText("Understood as:")).toHaveCount(0);
  await expect(section(page, "Songs").getByRole("row").filter({ hasText: "Œuvre Noire" })).toBeVisible();
});

test("nothing found offers an online search", async ({ page }) => {
  // Searching everywhere (the default) already shows the online results below.
  await search(page, "zzqxnotathing");
  await expect(main(page).getByText("No matches in your library", { exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "Search online" })).toHaveCount(0);

  // Library only: nothing found offers to search online instead.
  await main(page).getByRole("button", { name: "Online", pressed: true }).click();
  await expect(page).toHaveURL(/tab=library/);
  const online = page.getByRole("link", { name: "Search online" });
  await expect(online).toBeVisible();
  await online.click();
  await expect(page).toHaveURL(/tab=remote/);
});

test("top bar suggestions navigate to the item", async ({ page }) => {
  await page.goto("/");
  await appReady(page);
  const box = page.getByRole("search").getByRole("textbox", { name: "Search" });
  await box.fill("кино");
  const list = page.getByRole("listbox");
  await expect(list).toBeVisible();
  const opt = list.getByRole("option").filter({ hasText: "Кино Звёзды" }).filter({ hasText: "artist" });
  await expect(opt).toBeVisible();
  await opt.click();
  await expect(page.getByRole("heading", { level: 1, name: "Кино Звёзды" })).toBeVisible();

  // Enter without picking a suggestion runs a full search.
  await box.fill("Ünïcode");
  await box.press("Enter");
  await expect(page).toHaveURL(/\/search\?q=/);
  await expect(section(page, "Albums").getByRole("link", { name: "Ünïcode Hits Vol. 1", exact: true }).first()).toBeVisible();
});
