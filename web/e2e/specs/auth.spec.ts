import { OWNER } from "../support/env";
import { appReady, expect, test, useFreshServer } from "../support/fixtures";

test.describe("first-run setup", () => {
  // A server without JAMMIE_OWNER_* shows the setup screen.
  useFreshServer("auth-setup", { owner: false });

  test("creates the owner account and lands in the app", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Welcome to Jammie" })).toBeVisible();

    await page.getByLabel("Username").fill("Owner Ünïcode");
    await page.getByLabel(/^Password/).fill("correct horse battery");
    await page.getByLabel("Confirm password").fill("correct horse batterx");
    await expect(page.getByText("Passwords don't match")).toBeVisible();
    await expect(page.getByRole("button", { name: "Create account" })).toBeDisabled();

    await page.getByLabel("Confirm password").fill("correct horse battery");
    await expect(page.getByText("Passwords don't match")).toHaveCount(0);
    await page.getByRole("button", { name: "Create account" }).click();
    await appReady(page);

    // Setup is one-shot: a reload goes straight to the app, and the server no longer offers setup.
    await page.reload();
    await appReady(page);
    const info = await (await page.request.get("/api/v1/server/info")).json();
    expect(info.setup_required).toBe(false);

    // The new account can sign in from a fresh context.
    await page.context().clearCookies();
    await page.evaluate(() => localStorage.clear());
    await page.reload();
    await expect(page.getByRole("heading", { name: "Sign in to Jammie" })).toBeVisible();
    await page.getByLabel("Username").fill("Owner Ünïcode");
    await page.getByLabel("Password").fill("correct horse battery");
    await page.getByRole("button", { name: "Sign in" }).click();
    await appReady(page);
  });
});

test.describe("sign in / out", () => {
  test("wrong password shows a message, right password signs in", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Sign in to Jammie" })).toBeVisible();
    await page.getByLabel("Username").fill(OWNER.username);
    await page.getByLabel("Password").fill("not-the-password");
    await page.getByRole("button", { name: "Sign in" }).click();
    const alert = page.getByRole("alert");
    await expect(alert).toBeVisible();
    await expect(alert).toContainText(/password|credentials|invalid/i);
    await expect(page.getByRole("navigation", { name: "Main" })).toHaveCount(0);

    await page.getByLabel("Password").fill(OWNER.password);
    await page.getByRole("button", { name: "Sign in" }).click();
    await appReady(page);
    await expect(page.getByRole("alert")).toHaveCount(0);

    // The session survives a reload (HttpOnly cookie).
    await page.reload();
    await appReady(page);
  });

  test("log out from the account menu", async ({ page, signIn }) => {
    await signIn();
    await page.goto("/");
    await appReady(page);
    await page.getByRole("button", { name: "Account" }).click();
    await page.getByRole("menuitem", { name: "Log out" }).click();
    await expect(page.getByRole("heading", { name: "Sign in to Jammie" })).toBeVisible();

    // The device token is revoked: a reload stays on the sign-in screen.
    await page.reload();
    await expect(page.getByRole("heading", { name: "Sign in to Jammie" })).toBeVisible();
  });

  test("a 401 from the API sends the user back to sign in", async ({ page, signIn }) => {
    await signIn();
    await page.goto("/albums");
    await appReady(page);
    // The session disappears behind the app's back (cookie expired / device revoked elsewhere).
    await page.context().clearCookies();
    // Navigating makes the app hit the API; a background refetch may get there first and
    // already swap in the sign-in screen, so the click is best-effort.
    await page
      .getByRole("navigation", { name: "Main" })
      .getByRole("link", { name: "Artists" })
      .click({ timeout: 5_000 })
      .catch(() => undefined);
    await expect(page.getByRole("heading", { name: "Sign in to Jammie" })).toBeVisible();

    // Signing in again brings the app back.
    await page.getByLabel("Username").fill(OWNER.username);
    await page.getByLabel("Password").fill(OWNER.password);
    await page.getByRole("button", { name: "Sign in" }).click();
    await appReady(page);
  });
});
