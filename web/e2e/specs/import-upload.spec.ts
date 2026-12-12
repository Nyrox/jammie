import { runState } from "../support/env";
import { appReady, expect, test, useFreshServer } from "../support/fixtures";
import { LIBRARY, fixturePaths } from "../support/media";

// Upload into an empty server so the import is observable from start to finish.
useFreshServer("import-upload");

test("upload a folder of music through the Import page", async ({ page, signIn, api }) => {
  const lib = fixturePaths(runState().fixturesDir).library;
  await signIn();
  await page.goto("/import");
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Import" })).toBeVisible();
  await expect(page.getByRole("tab", { name: "Upload" })).toHaveAttribute("aria-selected", "true");

  // "Choose folder" opens a webkitdirectory picker: relative paths (Artist - Album/file) are kept.
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: "Choose folder" }).click();
  await (await chooser).setFiles(lib);
  const audioCount = LIBRARY.reduce((n, a) => n + a.tracks.length, 0);
  await expect(page.getByText(`${audioCount} audio files + 1 extras`)).toBeVisible();
  await expect(page.getByText(/Café Ümlaut|Cafe Umlaut/).first()).toBeVisible();

  await page.getByRole("button", { name: "Upload", exact: true }).click();
  await expect(page.getByText("Upload complete — the import is running.")).toBeVisible({ timeout: 60_000 });

  // Follow the job on the Activity page until it is done (live over the websocket).
  await page.getByRole("link", { name: "View progress" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Activity" })).toBeVisible();
  const job = page.locator("li").filter({ hasText: `Import ${audioCount + 1} uploaded files` }).first();
  await expect(job).toBeVisible();
  await expect(job.locator('[aria-label="Done"]')).toBeVisible({ timeout: 90_000 });
  const done = await api.get<{ items: { kind: string; status: string; result: { imported: number; failed: number } }[] }>("/jobs", {
    kind: "import.files",
  });
  expect(done.items[0].status).toBe("done");
  expect(done.items[0].result.failed).toBe(0);
  expect(done.items[0].result.imported).toBe(audioCount);

  // Library: non-English names survive the round trip.
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Artists" }).click();
  for (const name of ["宇多田ヒカリ", "Кино Звёзды", "Céline Dröme", "Ábel Ørsted", "Zebra Ångström"]) {
    await expect(page.locator("#main a.font-semibold[href^='/artists/']").getByText(name, { exact: true }), name).toBeVisible();
  }
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Albums" }).click();
  await expect(page.getByText(`${LIBRARY.length} albums`)).toBeVisible();
  for (const a of LIBRARY) await expect(page.locator("#main").getByRole("link", { name: a.album, exact: true }).first(), a.album).toBeVisible();

  // Multi-disc FLAC; a "feat." inside a title is kept as written (see the fixme in browse.spec.ts).
  await page.locator("#main").getByRole("link", { name: "夜明けのうた", exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name: "夜明けのうた" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Disc 2" })).toBeVisible();
  const sakura = page.locator("#main").getByRole("row").filter({ hasText: "桜吹雪" });
  await expect(sakura).toContainText("桜吹雪 (feat. Björk Guðmundsdóttir)");

  // "Artist feat. Other" in the artist tag (MP3) becomes two credited artists.
  await page.goto("/songs");
  const kukushka = page.locator("#main").getByRole("row").filter({ hasText: "Кукушка" });
  await expect(kukushka.getByRole("link", { name: "Кино Звёзды" })).toBeVisible();
  await expect(kukushka.getByRole("link", { name: "Земфира" })).toBeVisible();

  // Compilation: album artist is "Various Artists", tracks keep their own artists.
  const hits = await api.get<{ items: { title: string; artist_credit: string; album_type: string }[] }>("/albums", { limit: 50 });
  const comp = hits.items.find((a) => a.title === "Ünïcode Hits Vol. 1")!;
  expect(comp.artist_credit).toBe("Various Artists");
  expect(comp.album_type).toBe("compilation");
});
