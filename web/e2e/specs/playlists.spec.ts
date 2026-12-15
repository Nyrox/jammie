import type { Page } from "@playwright/test";
import { appReady, expect, test } from "../support/fixtures";

const main = (page: Page) => page.locator("#main");
const h1 = (page: Page) => page.getByRole("heading", { level: 1 });
/** Track titles of the playlist rows, in order. */
const rowTitles = (page: Page) => main(page).locator("ol > li .font-medium").allInnerTexts();
const created: string[] = [];

test.beforeEach(async ({ signIn }) => {
  await signIn();
});

test.afterAll(async ({ api }) => {
  for (const id of created) await api.del(`/playlists/${id}`).catch(() => undefined);
});

async function newPlaylist(page: Page, name: string, opts: { description?: string; smart?: string } = {}) {
  await page.goto("/playlists");
  await appReady(page);
  await page.getByRole("button", { name: "New playlist" }).click();
  const dialog = page.getByRole("dialog", { name: "New playlist" });
  await dialog.getByLabel("Name").fill(name);
  if (opts.description) await dialog.getByLabel("Description").fill(opts.description);
  if (opts.smart) {
    await dialog.getByRole("switch", { name: "Smart playlist" }).click();
    await dialog.getByRole("textbox", { name: "Filter" }).fill(opts.smart);
  }
  await expect(dialog.getByRole("button", { name: "Create" })).toBeEnabled();
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(page).toHaveURL(/\/playlists\/[^/]+$/);
  await expect(h1(page)).toHaveText(name);
  const id = page.url().split("/").pop()!;
  created.push(id);
  return id;
}

test("manual playlist: create, add an album and a track, drag to reorder, remove", async ({ page, api }) => {
  const name = "Road trip ✈ Дорога «été»";
  const id = await newPlaylist(page, name, { description: "Für unterwegs — 旅のうた" });
  await expect(main(page).getByText("Für unterwegs — 旅のうた")).toBeVisible();
  await expect(main(page).getByText("This playlist is empty")).toBeVisible();

  // Add a whole album from its card's context menu.
  await page.goto("/albums");
  await main(page).getByRole("link", { name: "Nordlys" }).first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Add to playlist…" }).click();
  const add = page.getByRole("dialog", { name: "Add to playlist" });
  await add.getByRole("button", { name: new RegExp(name) }).click();
  await expect(page.getByText(`Added 3 songs to ${name}`)).toBeVisible();

  // And one track from an album page.
  await page.goto(`/albums/${await api.albumId("Группа крови")}`);
  const row = main(page).getByRole("row").filter({ hasText: "Кукушка" });
  await row.hover();
  await row.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Add to playlist…" }).click();
  await add.getByRole("button", { name: new RegExp(name) }).click();
  await expect(page.getByText(`Added 1 song to ${name}`)).toBeVisible();

  await page.goto(`/playlists/${id}`);
  await expect(main(page).getByText(/^4 songs/)).toBeVisible();
  await expect.poll(() => rowTitles(page)).toEqual(["Aurora", "Fjord", "Midnattssol", "Кукушка"]);

  // Drag Midnattssol (the whole row) above Aurora.
  const handle = main(page).locator("ol > li").filter({ hasText: "Midnattssol" });
  const target = main(page).locator("ol > li").filter({ hasText: "Aurora" });
  const from = (await handle.boundingBox())!;
  const to = (await target.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2 - 10, { steps: 3 });
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2 - 4, { steps: 12 });
  await page.mouse.up();
  await expect.poll(() => rowTitles(page)).toEqual(["Midnattssol", "Aurora", "Fjord", "Кукушка"]);

  // Remove Fjord.
  const fjord = main(page).locator("ol > li").filter({ hasText: "Fjord" });
  await fjord.hover();
  await fjord.getByRole("button", { name: "Remove from playlist" }).click();
  await expect.poll(() => rowTitles(page)).toEqual(["Midnattssol", "Aurora", "Кукушка"]);

  // The server has the same order.
  await expect
    .poll(async () => {
      const d = await api.get<{ items: { track: { title: string } | null }[] }>(`/playlists/${id}`);
      return d.items.map((i) => i.track?.title);
    })
    .toEqual(["Midnattssol", "Aurora", "Кукушка"]);
  await page.reload();
  await expect.poll(() => rowTitles(page)).toEqual(["Midnattssol", "Aurora", "Кукушка"]);
  await page.goto("/playlists");
  await expect(main(page).getByText(name, { exact: true }).first()).toBeVisible();
});

test("smart playlist follows its filter; editing the rules updates it", async ({ page }) => {
  await newPlaylist(page, "Chanson ≥ 2023", { smart: "genre:chanson year:>=2023" });
  await expect(main(page).getByText("Smart playlist", { exact: true })).toBeVisible();
  await expect.poll(async () => (await rowTitles(page)).sort()).toEqual(["Brûlure", "Renaissance"]);

  const rules = main(page).getByRole("textbox", { name: "Filter" });
  await expect(rules).toHaveValue("genre:chanson year:>=2023");
  await rules.fill("genre:chanson");
  await main(page).getByRole("button", { name: "Save rules" }).click();
  await expect(page.getByText("Rules saved")).toBeVisible();
  await expect
    .poll(async () => (await rowTitles(page)).sort())
    .toEqual(["Brûlure", "Naïve Señorita", "Renaissance", "Œuvre Noire", "Été Indien"].sort());
  // No manual reordering in smart playlists.
  await expect(main(page).locator('[aria-roledescription="Reorderable song"]')).toHaveCount(0);
});
