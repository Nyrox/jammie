import { activeAudio, expectAudioAdvancing, instrumentAudio } from "../support/audio";
import { appReady, expect, test } from "../support/fixtures";

// Two browsers signed in as the same user: B sees what A plays and remote-controls it.

test("B sees A's session and pauses / skips A remotely", async ({ newDevice, api }) => {
  const A_NAME = "Wohnzimmer Ünïcode A";
  const a = await newDevice(A_NAME);
  const b = await newDevice("Phone B");
  await instrumentAudio(a.page);

  await a.page.goto(`/albums/${await api.albumId("Nordlys")}`);
  await appReady(a.page);
  await a.page.locator("#main").getByRole("button", { name: "Play", exact: true }).click();
  await expectAudioAdvancing(a.page);

  await b.page.goto("/");
  await appReady(b.page);
  await b.page.locator("footer").getByRole("button", { name: "Devices" }).click();
  await expect(b.page.getByRole("heading", { name: "Devices" })).toBeVisible();
  const card = b.page.locator("li").filter({ hasText: A_NAME });
  await expect(card).toBeVisible();
  await expect(card.getByText("Playing", { exact: true })).toBeVisible();
  await expect(card.getByText("Aurora", { exact: true })).toBeVisible();

  // Pause A from B.
  await card.getByRole("button", { name: "Pause" }).click();
  await expect.poll(async () => (await activeAudio(a.page))?.paused, { timeout: 10_000 }).toBe(true);
  await expect(card.getByText("Idle", { exact: true })).toBeVisible();

  // Resume and skip from B.
  await card.getByRole("button", { name: "Play", exact: true }).click();
  await expectAudioAdvancing(a.page);
  await card.getByRole("button", { name: "Next" }).click();
  await expect(a.page.locator("footer").getByText("Fjord", { exact: true })).toBeVisible();
  await expect(card.getByText("Fjord", { exact: true })).toBeVisible();
  await expectAudioAdvancing(a.page);

  // Clean up: stop A.
  await a.page.locator("footer").getByRole("button", { name: "Pause" }).click();
});
