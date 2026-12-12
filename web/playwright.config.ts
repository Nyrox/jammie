import { defineConfig, devices } from "@playwright/test";

// End-to-end tests: the real web client against the real Rust server.
//   pnpm test:e2e                      # both projects (builds web + server first)
//   pnpm test:e2e --project=app        # production-like only (server serves web/dist)
//   pnpm test:e2e --project=dev        # Vite dev server proxying /api to the backend
//   E2E_SKIP_BUILD=1 pnpm test:e2e     # reuse existing builds
// See e2e/README.md for details.
export default defineConfig({
  testDir: "./e2e",
  globalSetup: "./e2e/global-setup.ts",
  globalTeardown: "./e2e/global-teardown.ts",
  // Specs share one seeded server; run them one at a time so they can't disturb each other.
  workers: 1,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }], ["github"]] : [["list"], ["html", { open: "never" }]],
  use: {
    ...devices["Desktop Chrome"],
    viewport: { width: 1440, height: 900 },
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    launchOptions: { args: ["--autoplay-policy=no-user-gesture-required"] },
  },
  projects: [
    { name: "app", testDir: "./e2e/specs" },
    { name: "dev", testDir: "./e2e/dev" },
  ],
});
