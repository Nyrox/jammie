import type { Page } from "@playwright/test";
import type { Api } from "../support/api";
import { appReady, expect, test } from "../support/fixtures";

// Edits become manual overrides; reverting hands the field back to automatic metadata.
// The suite shares one library, so whatever happens here is reverted afterwards.

const ALBUM = "Second Souffle";
const TRACK = "Renaissance";
const NEW_ALBUM_TITLE = "Second Souffle — «Édition» 第2版 & <b>Ünïcode</b> \"quoted\"";
const NEW_LABEL = "Étiquette & Fils™ / Лейбл";
const NEW_TRACK_TITLE = "Renaissance (Version «spéciale») — 再生 / Ренессанс";

const main = (page: Page) => page.locator("#main");
const h1 = (page: Page) => page.getByRole("heading", { level: 1 });

/** Put the album and track back as imported: original values, no overrides. */
async function restore(api: Api) {
  const albums = await api.get<{ items: { id: string; title: string }[] }>("/albums", { limit: 200 });
  const id = albums.items.find((a) => a.title === ALBUM || a.title === NEW_ALBUM_TITLE)?.id;
  if (!id) return;
  // Write the original values first (in case a test failed half way), then drop the overrides;
  // reverting restores what the fields held before the first edit.
  await api.patch(`/albums/${id}`, { title: ALBUM, label: "" });
  const d = await api.get<{ overrides: string[]; discs: { tracks: { id: string; title: string }[] }[] }>(`/albums/${id}`);
  for (const f of d.overrides) await api.del(`/albums/${id}/overrides/${encodeURIComponent(f)}`);
  for (const t of d.discs.flatMap((x) => x.tracks)) {
    if (t.title === NEW_TRACK_TITLE || t.title === TRACK) await api.patch(`/tracks/${t.id}`, { title: TRACK, lyrics: "" });
    const td = await api.get<{ overrides: string[] }>(`/tracks/${t.id}`);
    for (const f of td.overrides) await api.del(`/tracks/${t.id}/overrides/${encodeURIComponent(f)}`);
  }
}

test.beforeEach(async ({ signIn }) => {
  await signIn();
});

test.afterEach(async ({ api }) => {
  await restore(api);
});

test("edit an album with special characters, survives reload, revert the override", async ({ page, api }) => {
  const id = await api.albumId(ALBUM);
  await page.goto(`/albums/${id}`);
  await appReady(page);
  await expect(h1(page)).toHaveText(ALBUM);

  await main(page).getByRole("button", { name: "More", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Edit metadata…" }).click();
  const dialog = page.getByRole("dialog", { name: "Edit album" });
  await expect(dialog).toBeVisible();
  const title = dialog.getByLabel("Title", { exact: true });
  await expect(title).toHaveValue(ALBUM);
  await title.fill(NEW_ALBUM_TITLE);
  await dialog.getByLabel("Label", { exact: true }).fill(NEW_LABEL);
  await expect(dialog.getByText("2 change(s)")).toBeVisible();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Saved", { exact: true })).toBeVisible();

  // Rendered as text (no HTML injection), everywhere the album shows up.
  await expect(h1(page)).toHaveText(NEW_ALBUM_TITLE);
  await expect(main(page).locator("b")).toHaveCount(0);
  await expect(main(page).getByText(NEW_LABEL)).toBeVisible();
  await page.reload();
  await expect(h1(page)).toHaveText(NEW_ALBUM_TITLE);
  await expect(main(page).getByText(NEW_LABEL)).toBeVisible();
  await page.goto("/albums");
  await expect(main(page).getByText(NEW_ALBUM_TITLE, { exact: true }).first()).toBeVisible();

  // The edited fields are marked as overrides; reverting one hands it back to automatic metadata.
  await page.goto(`/albums/${id}`);
  await main(page).getByRole("button", { name: "More", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Edit metadata…" }).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: /^Revert .* \(manual override\)$/ })).toHaveCount(2);
  await expect(dialog.getByRole("button", { name: "Revert Label (manual override)" })).toBeVisible();
  await dialog.getByRole("button", { name: "Revert Title (manual override)" }).click();
  await expect(page.getByText("Reverted title")).toBeVisible();
  await expect(dialog.getByRole("button", { name: /^Revert .* \(manual override\)$/ })).toHaveCount(1);
  await expect(dialog.getByRole("button", { name: "Revert Label (manual override)" })).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  // The label stays overridden.
  await expect(main(page).getByText(NEW_LABEL)).toBeVisible();
  const d = await api.get<{ overrides: string[] }>(`/albums/${id}`);
  expect(d.overrides).toEqual(["label"]);
});

// Reverting puts back the value the field had before its first manual edit (here: the file tags),
// even when MusicBrainz doesn't identify the album.
test("reverting an override restores the automatic (tagged) value", async ({ page, api }) => {
  const id = await api.albumId(ALBUM);
  await api.patch(`/albums/${id}`, { title: NEW_ALBUM_TITLE });
  await page.goto(`/albums/${id}`);
  await appReady(page);
  await expect(h1(page)).toHaveText(NEW_ALBUM_TITLE);
  await main(page).getByRole("button", { name: "More", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Edit metadata…" }).click();
  const dialog = page.getByRole("dialog", { name: "Edit album" });
  await dialog.getByRole("button", { name: "Revert Title (manual override)" }).click();
  await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(ALBUM);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(h1(page)).toHaveText(ALBUM);
});

test("edit a track title and lyrics, survives reload, revert an override", async ({ page, api }) => {
  const albumId = await api.albumId(ALBUM);
  await page.goto(`/albums/${albumId}`);
  await appReady(page);
  const row = main(page).getByRole("row").filter({ hasText: TRACK });
  await row.hover();
  await row.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Edit metadata…" }).click();
  const dialog = page.getByRole("dialog", { name: "Edit track" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(TRACK);
  await dialog.getByLabel("Title", { exact: true }).fill(NEW_TRACK_TITLE);
  const lyrics = "Première ligne — «ça va»\n二行目の歌詞\nТретья строка & <i>конец</i>";
  await dialog.getByLabel("Lyrics", { exact: true }).fill(lyrics);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  await expect(main(page).getByRole("row").filter({ hasText: NEW_TRACK_TITLE })).toBeVisible();
  await page.reload();
  const edited = main(page).getByRole("row").filter({ hasText: NEW_TRACK_TITLE });
  await expect(edited).toBeVisible();

  const trackId = await api.trackId(NEW_TRACK_TITLE);
  const td = await api.get<{ overrides: string[]; lyrics: string | null }>(`/tracks/${trackId}`);
  expect([...td.overrides].sort()).toEqual(["lyrics", "title"]);
  expect(td.lyrics).toBe(lyrics);

  await page.goto(`/tracks/${trackId}`);
  await expect(h1(page)).toHaveText(NEW_TRACK_TITLE);

  // Revert the title from the track page's editor.
  await main(page).getByRole("button", { name: "More", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Edit metadata…" }).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByLabel("Lyrics", { exact: true })).toHaveValue(lyrics);
  await dialog.getByRole("button", { name: "Revert Title (manual override)" }).click();
  await expect(page.getByText("Reverted title")).toBeVisible();
  await expect(dialog.getByRole("button", { name: /^Revert .* \(manual override\)$/ })).toHaveCount(1);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  const after = await api.get<{ overrides: string[] }>(`/tracks/${trackId}`);
  expect(after.overrides).toEqual(["lyrics"]);
});
