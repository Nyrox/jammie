import type { Page } from "@playwright/test";
import { expectAudioAdvancing, instrumentAudio } from "../support/audio";
import { appReady, expect, test } from "../support/fixtures";

const main = (page: Page) => page.locator("#main");
const queue = (page: Page) => page.getByRole("complementary", { name: "Queue" });
const FEATURES = /Genre match|Same artist|Similar artist|Co-listening|Shared tags|Your rating|Play count|Freshness|Era|Novelty/;

test.beforeEach(async ({ page, signIn }) => {
  await instrumentAudio(page);
  await signIn(page, "e2e radio");
});

test("start radio from an artist: it plays and every queued track says why", async ({ page, api }) => {
  await page.goto(`/artists/${await api.artistId("Céline Dröme")}`);
  await appReady(page);
  await main(page).getByRole("button", { name: "Start radio" }).click();
  await expect(page.getByText(/\d+ songs/).first()).toBeVisible();
  await expectAudioAdvancing(page);

  await page.locator("footer").getByRole("button", { name: "Queue" }).click();
  await expect(queue(page)).toBeVisible();
  const why = queue(page).getByRole("button", { name: "Why this song?" });
  await expect(why.first()).toBeVisible();
  // One reason button per queued library track.
  const items = await queue(page).locator("li").count();
  expect(await why.count()).toBe(items);
  await why.first().click();
  await expect(queue(page).getByText(FEATURES).first()).toBeVisible();
  // A seed artist's own tracks are explained as such.
  await expect(queue(page).getByText("Same artist").first()).toBeVisible();
});
