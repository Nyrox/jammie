import fs from "node:fs";
import path from "node:path";
import { runState } from "../support/env";
import { appReady, expect, test, useFreshServer } from "../support/fixtures";
import { FOLDER_ALBUM, albumDir, fixturePaths } from "../support/media";

const roots = () => [fixturePaths(runState().fixturesDir).folderRoot];

// JAMMIE_IMPORT_ROOTS is read at startup, so this spec gets its own server.
const holder = { roots: [] as string[] };
test.beforeAll(() => {
  holder.roots = roots();
});
useFreshServer("import-folder", {
  get importRoots() {
    return roots();
  },
});

test("browse an import root and import a folder", async ({ page, signIn, api }) => {
  const root = holder.roots[0];
  const dir = albumDir(FOLDER_ALBUM);
  await signIn();
  await page.goto("/import");
  await appReady(page);
  await page.getByRole("tab", { name: "Server folder" }).click();

  const picker = page.getByRole("combobox", { name: "Import root" });
  await expect(picker).toBeVisible();
  // With a single import root the picker opens it directly.
  await expect(picker).not.toHaveValue("");
  const folder = page.locator("li").filter({ has: page.getByRole("button", { name: dir, exact: true }) });
  await expect(folder).toBeVisible();

  // Open the folder: its files are listed, then import it.
  await folder.getByRole("button", { name: dir, exact: true }).click();
  await expect(page.getByText("01 Brucke.flac")).toBeVisible();
  await expect(page.getByRole("button", { name: "Up" })).toBeVisible();
  await page.getByRole("button", { name: "Import this folder" }).click();
  await expect(page.getByText("Folder import started")).toBeVisible();

  await expect
    .poll(async () => (await api.get<{ items: { kind: string; status: string }[] }>("/jobs", { kind: "import.folder" })).items[0]?.status, {
      timeout: 90_000,
    })
    .toBe("done");
  await api.waitImportsIdle();

  await page.goto("/albums");
  await page.locator("#main").getByRole("link", { name: FOLDER_ALBUM.album, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name: FOLDER_ALBUM.album })).toBeVisible();
  await expect(page.locator("#main").getByRole("link", { name: FOLDER_ALBUM.albumArtist }).first()).toBeVisible();
  const rows = page.locator("#main").getByRole("row");
  await expect(rows).toHaveCount(2);
  await expect(rows.filter({ hasText: "Ström" })).toContainText("Søren Kierkegård");
  const cover = page.getByRole("button", { name: "Change cover" }).locator("img");
  await expect(cover).toHaveAttribute("src", /\/media\/art\//);

  // Without "delete after import" the source files stay where they were.
  expect(fs.existsSync(path.join(root, dir, "01 Brucke.flac"))).toBe(true);
});

test("paths outside the import roots are refused", async ({ api }) => {
  const outside = path.resolve(holder.roots[0], "..", "library");
  await expect(api.get("/imports/folders", { path: outside })).rejects.toThrow(/40[03]/);
  await expect(api.post("/imports/folder", { path: outside, delete_after_import: false })).rejects.toThrow(/40[03]/);
});
