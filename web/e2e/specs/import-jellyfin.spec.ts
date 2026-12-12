import path from "node:path";
import { runState } from "../support/env";
import { appReady, expect, test, useFreshServer } from "../support/fixtures";
import { connectJellyfinWithPassword, startJellyfinMock, type JellyfinMock } from "../support/jellyfin-mock";
import { LIBRARY, albumDir, fixturePaths } from "../support/media";

// Jellyfin source: two albums from the fixture library, with user data to carry over.
const ALBUMS = LIBRARY.filter((a) => a.key === "kino" || a.key === "souffle");
const KNOWN = [
  /^\/Users\/AuthenticateByName$/,
  /^\/System\/Info$/,
  /^\/Users$/,
  /^\/Users\/Me$/,
  /^\/Library\/VirtualFolders$/,
  /^\/Items$/,
  /^\/Playlists\/[^/]+\/Items$/,
  /^\/Items\/[^/]+\/Download$/,
  /^\/Items\/[^/]+\/Images\/Primary$/,
];

let jf: JellyfinMock;
test.beforeAll(async () => {
  const fx = fixturePaths(runState().fixturesDir);
  jf = await startJellyfinMock({
    libraryDir: fx.library,
    albums: ALBUMS,
    userData: {
      Кукушка: { playCount: 7, lastPlayed: "2026-11-30T20:15:00.0000000Z" },
      "Звезда по имени Солнце": { playCount: 3, favorite: true, lastPlayed: "2026-12-01T08:00:00.0000000Z" },
    },
    favoriteAlbums: ["Second Souffle"],
    favoriteArtists: ["Кино Звёзды"],
    playlist: { name: "Jelly Favs ✨", titles: ["Brûlure", "Кукушка"] },
    // Album art served at /Items/{album}/Images/Primary (the OGG files have no embedded cover).
    coverFile: path.join(fx.library, albumDir(LIBRARY.find((a) => a.key === "cafe")!), "cover.jpg"),
  });
});
test.afterAll(async () => {
  await jf?.close();
});

useFreshServer("import-jellyfin");

test.describe.configure({ mode: "serial" });

test.describe("wrong credentials", () => {
  // The server answers 422 (upstream_unauthorized): Jellyfin rejected the password, which is not
  // a problem with the Jammie session, so it must not be a 401.
  test.use({ allowConsole: /status of 422 \(Unprocessable Entity\)/ });

  test("wrong Jellyfin credentials show a clear error", async ({ page, signIn }) => {
    await signIn();
    await page.goto("/import");
    await appReady(page);
    const res = page.waitForResponse((r) => r.url().includes("/imports/jellyfin/connect"));
    await connectJellyfinWithPassword(page, jf.url, jf.user.name, "wrong-password");
    expect((await res).status()).toBe(422);
    await expect(page.getByText(/Jellyfin rejected the credentials/i)).toBeVisible();
    // Still signed in to Jammie and still on step 1.
    await expect(page.getByLabel("Server URL")).toBeVisible();
  });
});

test("connect, import, and carry over play counts, favourites and playlists", async ({ page, signIn, api }) => {
  await signIn();
  await page.goto("/import");
  await appReady(page);
  await connectJellyfinWithPassword(page, jf.url, jf.user.name, jf.user.password);

  // Step 2: server summary, user, music libraries only.
  await expect(page.getByText("Mock Jellyfin Ünïcode")).toBeVisible();
  await expect(page.getByText("Jellyfin 10.10.7 · 5 tracks")).toBeVisible();
  await expect(page.getByLabel("Import history and favourites of")).toHaveValue(jf.user.id);
  await expect(page.getByRole("checkbox", { name: "Music (music)" })).toBeChecked();
  await expect(page.getByRole("checkbox", { name: /Movies/ })).toHaveCount(0);
  for (const s of ["Play counts & last played", "Favourites → loved", "Playlists"]) {
    await expect(page.getByRole("switch", { name: s })).toHaveAttribute("aria-checked", "true");
  }
  await page.getByRole("button", { name: "Start import" }).click();
  await expect(page.getByText("Import running")).toBeVisible();

  await expect
    .poll(async () => (await api.get<{ items: { kind: string; status: string; error: string | null }[] }>("/jobs", { kind: "import.jellyfin" })).items[0]?.status, {
      timeout: 120_000,
    })
    .toBe("done");
  await api.waitImportsIdle();
  const job = (await api.get<{ items: { result: { imported: number; failed: number; playlists: number; favorites: number } }[] }>("/jobs", { kind: "import.jellyfin" })).items[0];
  expect(job.result).toMatchObject({ imported: 5, failed: 0, playlists: 1 });

  // The importer only used the Jellyfin endpoints the mock implements, always authenticated.
  const unknown = jf.requests.filter((r) => !KNOWN.some((re) => re.test(r.path)));
  expect(unknown, JSON.stringify(unknown)).toEqual([]);
  // (Sign-in and item images are anonymous in Jellyfin too.)
  const anonymous = /^\/Users\/AuthenticateByName$|^\/Items\/[^/]+\/Images\//;
  expect(jf.requests.filter((r) => !anonymous.test(r.path) && !r.authed)).toEqual([]);
  expect(jf.requests.filter((r) => /\/Download$/.test(r.path))).toHaveLength(5);

  // Library: both albums with their tracks.
  await page.goto("/albums");
  for (const a of ALBUMS) await expect(page.locator("#main").getByRole("link", { name: a.album, exact: true }).first()).toBeVisible();

  // Play counts and last played came along.
  const tracks = await api.get<{ items: { id: string; title: string; play_count: number; loved: boolean }[] }>("/tracks", { limit: 50 });
  const kukushka = tracks.items.find((t) => t.title === "Кукушка")!;
  await page.goto(`/tracks/${kukushka.id}`);
  await expect(page.getByRole("heading", { level: 1, name: "Кукушка" })).toBeVisible();
  await expect(page.getByText(/^7 plays/)).toBeVisible();

  // Favourites → loved (track, album, artist).
  const star = tracks.items.find((t) => t.title === "Звезда по имени Солнце")!;
  await page.goto(`/tracks/${star.id}`);
  await expect(page.getByRole("button", { name: "Unlove" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByText(/^3 plays/)).toBeVisible();
  const albums = await api.get<{ items: { id: string; title: string; loved: boolean; cover: string | null }[] }>("/albums", { limit: 50 });
  expect(albums.items.find((a) => a.title === "Second Souffle")?.loved).toBe(true);
  // Cover fetched from Jellyfin's image endpoint.
  expect(albums.items.find((a) => a.title === "Second Souffle")?.cover).toBeTruthy();
  expect(albums.items.find((a) => a.title === "Группа крови")?.loved).toBe(false);
  const artists = await api.get<{ items: { name: string; loved: boolean }[] }>("/artists", { limit: 50 });
  expect(artists.items.find((a) => a.name === "Кино Звёзды")?.loved).toBe(true);

  // Playlist recreated in Jellyfin order.
  await page.goto("/playlists");
  await page.locator("#main").getByRole("link", { name: "Jelly Favs ✨" }).first().click();
  await expect(page.getByRole("heading", { level: 1, name: "Jelly Favs ✨" })).toBeVisible();
  const items = page.locator("#main li").filter({ has: page.getByRole("button", { name: /^Reorder / }) });
  await expect(items).toHaveCount(2);
  await expect(items.nth(0)).toContainText("Brûlure");
  await expect(items.nth(1)).toContainText("Кукушка");

  // Re-running is idempotent: nothing is downloaded twice.
  const before = jf.requests.filter((r) => /\/Download$/.test(r.path)).length;
  const conn = { url: jf.url, username: jf.user.name, password: jf.user.password };
  const info = await api.post<{ libraries: { id: string }[] }>("/imports/jellyfin/connect", conn);
  const again = await api.post<{ job_id: string }>("/imports/jellyfin", {
    connect: conn,
    user_id: jf.user.id,
    library_ids: info.libraries.map((l) => l.id),
    import_play_counts: true,
    import_favorites: true,
    import_playlists: true,
  });
  await api.waitJob(again.job_id);
  expect(jf.requests.filter((r) => /\/Download$/.test(r.path)).length).toBe(before);
  const after = await api.get<{ items: unknown[] }>("/tracks", { limit: 50 });
  expect(after.items).toHaveLength(5);
});
