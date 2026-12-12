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
  await main(page).getByRole("button", { name: "Start artist radio" }).click();
  await expect(page.getByText(/\d+ tracks/).first()).toBeVisible();
  await expectAudioAdvancing(page);

  await page.locator("footer").getByRole("button", { name: "Queue" }).click();
  await expect(queue(page)).toBeVisible();
  const why = queue(page).getByRole("button", { name: "Why this track?" });
  await expect(why.first()).toBeVisible();
  // One reason button per queued library track.
  const items = await queue(page).locator("li").count();
  expect(await why.count()).toBe(items);
  await why.first().click();
  await expect(queue(page).getByText(FEATURES).first()).toBeVisible();
  // A seed artist's own tracks are explained as such.
  await expect(queue(page).getByText("Same artist").first()).toBeVisible();
});

test("radio page: seed picker, presets switch the weights, reasons per track", async ({ page, api }) => {
  const presets = await api.get<{ preset: string; weights: Record<string, number> }[]>("/radio/presets");
  const weightOf = (preset: string, k: string) => presets.find((p) => p.preset === preset)!.weights[k].toFixed(2);

  await page.goto("/radio");
  await appReady(page);
  await page.getByRole("textbox", { name: "Add seed" }).fill("celine");
  await page.getByRole("button", { name: /Céline Dröme/ }).first().click();
  await expect(main(page).getByText("Céline Dröme").first()).toBeVisible();

  const shownWeight = (label: string) =>
    main(page)
      .locator("div[class*='grid-cols-[120px_1fr_36px]']")
      .filter({ has: page.getByRole("slider", { name: label, exact: true }) })
      .locator("span.font-mono");
  const balanced = main(page).getByRole("button", { name: /^Balanced/ });
  const discovery = main(page).getByRole("button", { name: /^Discovery/ });
  await expect(balanced).toHaveAttribute("aria-pressed", "true");
  await expect(shownWeight("Novelty")).toHaveText(weightOf("balanced", "novelty"));
  await discovery.click();
  await expect(discovery).toHaveAttribute("aria-pressed", "true");
  await expect(balanced).toHaveAttribute("aria-pressed", "false");
  for (const [label, key] of [
    ["Novelty", "novelty"],
    ["Similar artist", "similar_artist"],
    ["Play count", "popularity"],
  ]) {
    await expect(shownWeight(label)).toHaveText(weightOf("discovery", key));
  }

  await main(page).getByRole("button", { name: "Generate radio" }).click();
  const rows = main(page).locator("ol > li");
  await expect(rows.first()).toBeVisible();
  await rows.first().getByRole("button", { name: "Why this track?" }).click();
  await expect(rows.first().getByRole("button", { name: "Hide reasons" })).toHaveAttribute("aria-expanded", "true");
  await expect(rows.first().getByText(/\(value \d/).first()).toBeVisible();
  await expect(rows.first().getByText(FEATURES).first()).toBeVisible();

  // Another preset, generated again.
  await main(page).getByRole("button", { name: /^Deep cuts/ }).click();
  await expect(main(page).getByRole("button", { name: /^Deep cuts/ })).toHaveAttribute("aria-pressed", "true");
  const req = page.waitForRequest((r) => r.url().endsWith("/api/v1/radio") && r.method() === "POST");
  await main(page).getByRole("button", { name: "Generate radio" }).click();
  expect((await req).postDataJSON()).toMatchObject({ preset: "deep_cuts", seeds: [{ kind: "artist" }] });
  await expect(rows.first()).toBeVisible();

  // Play the generated radio.
  await main(page).getByRole("button", { name: "Play", exact: true }).click();
  await expectAudioAdvancing(page);
});
