import type { Page } from "@playwright/test";
import { appReady, expect, test } from "../support/fixtures";

// Every settings section renders; testing an unconfigured integration explains what's missing
// instead of crashing. Integration cards are located by their stable `#integration-<name>` ids
// so new connect / sign-in buttons don't affect this spec.

const SECTIONS: [id: string, link: string, heading: string][] = [
  ["account", "Account", "Account"],
  ["devices", "Devices", "Devices"],
  ["appearance", "Appearance", "Appearance"],
  ["notifications", "Notifications", "Notifications"],
  ["playback", "Playback", "Playback"],
  ["library", "Library", "Library"],
  ["integrations", "Integrations", "Integrations"],
  ["radio", "Radio", "Radio defaults"],
  ["offline", "Offline & storage", "Offline & storage"],
  ["admin", "Maintenance", "Maintenance"],
  ["about", "About", "About"],
];

const errorToast = (page: Page) => page.locator("[data-sonner-toast][data-type='error']");

test.beforeEach(async ({ signIn }) => {
  await signIn(undefined, "e2e settings");
});

test("every settings section loads and the section nav jumps to it", async ({ page }) => {
  await page.goto("/settings");
  await appReady(page);
  await expect(page.getByRole("heading", { level: 1, name: "Settings" })).toBeVisible();
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  for (const [id, link, heading] of SECTIONS) {
    const section = page.locator(`section#${id}`);
    await expect(section.getByRole("heading", { level: 2, name: heading, exact: true }), id).toBeVisible();
    await nav.getByRole("link", { name: link, exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`#${id}$`));
    await expect(section.getByRole("heading", { level: 2 }).first()).toBeInViewport();
  }
  // Signed-in device shows up in Account and Devices.
  await expect(page.locator("section#account")).toContainText("e2e settings");
  const thisDevice = page.locator("section#devices li").filter({ hasText: "this device" });
  await expect(thisDevice.getByRole("textbox", { name: "Device name" })).toHaveValue("e2e settings");
  // About shows the server version.
  await expect(page.locator("section#about")).toContainText(/\d+\.\d+\.\d+/);
});

test("testing unconfigured integrations shows a clear error, not a crash", async ({ page }) => {
  await page.goto("/settings#integrations");
  await appReady(page);
  const cases: [name: string, message: RegExp][] = [
    ["discogs", /Add a Discogs token first/],
    ["acoustid", /Add an AcoustID API key first/],
    ["lastfm", /Add a Last\.fm API key first/],
    ["rym", /Enable RateYourMusic first/],
  ];
  for (const [name, message] of cases) {
    const card = page.locator(`#integration-${name}`);
    await card.scrollIntoViewIfNeeded();
    await card.getByRole("button", { name: "Test", exact: true }).click();
    await expect(errorToast(page).filter({ hasText: message }), name).toBeVisible();
  }

  // Spotify without credentials: whatever the reason, it is an error message, not a crash.
  const spotify = page.locator("#integration-spotify");
  await spotify.getByRole("button", { name: "Test", exact: true }).click();
  await expect(errorToast(page).filter({ hasText: /\S{3,}/ }).first()).toBeVisible();
  await expect(page.getByRole("heading", { level: 1, name: "Settings" })).toBeVisible();
  await expect(page.locator("section#integrations")).toBeVisible();
});
