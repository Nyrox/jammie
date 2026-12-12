// Render smoke tests: the shell and the main pages mount against a mocked API without throwing.
import "fake-indexeddb/auto";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { AlbumDetail, AlbumSummary, HomeFeed, Me, ServerInfo, TrackSummary } from "@/api/types";

vi.mock("@/audio/bridge", () => ({ initAudio: () => undefined, getEngine: () => null }));
vi.mock("@/api/ws", () => ({
  startWebsocket: () => () => undefined,
  takeOver: async () => undefined,
  transferTo: async () => undefined,
  playOnDevice: async () => undefined,
  executeCommand: async () => undefined,
  send: () => false,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const quality = { tier: "lossless" as const, codec: "flac", bitrate: 900_000, sample_rate: 44_100, bit_depth: 16 };
const album: AlbumSummary = {
  id: "al1",
  title: "ラブレス",
  artist_credit: "My Bloody Valentine",
  artists: [{ id: "ar1", name: "My Bloody Valentine" }],
  album_type: "album",
  year: 1991,
  release_date: "1991-11-04",
  cover: null,
  cover_color: "#aa3366",
  track_count: 2,
  duration_ms: 400_000,
  added_at: 1_700_000_000_000,
  rating: 9,
  loved: true,
  play_count: 3,
  quality,
  providers: ["file", "youtube"],
  metadata_state: "matched",
};
const track = (id: string, n: number): TrackSummary => ({
  id,
  album_id: album.id,
  album_title: album.title,
  album_artist_credit: album.artist_credit,
  title: n === 1 ? "Only Shallow" : "Кино",
  artist_credit: album.artist_credit,
  artists: album.artists,
  disc_number: 1,
  track_number: n,
  duration_ms: 200_000,
  year: 1991,
  cover: null,
  cover_color: null,
  rating: null,
  loved: false,
  play_count: 0,
  last_played_at: null,
  is_bonus: false,
  quality,
  providers: ["file"],
  gain_db: -6,
  peak: 0.9,
  song_group: id,
  added_at: album.added_at,
});
const stats = { play_count: 3, skip_count: 0, ms_played: 1000, first_played_at: null, last_played_at: null };
const albumDetail: AlbumDetail = {
  album,
  secondary_types: [],
  label: "Creation",
  catalog_number: "CRE 060",
  country: "GB",
  comment: null,
  mb_release_group_id: null,
  mb_release_id: "abcdef12-0000",
  discs: [{ number: 1, title: null, tracks: [track("t1", 1), track("t2", 2)] }],
  genres: [{ id: "g1", name: "shoegaze", weight: 0.9, sources: ["rym", "musicbrainz"] }],
  tags: [{ id: "tag1", name: "favourites", color: "#f472b6" }],
  links: [{ provider: "musicbrainz", external_id: "x", url: "https://musicbrainz.org", confidence: 1, verified: true }],
  editions: [],
  missing_tracks: [{ disc_number: 1, track_number: 3, title: "Touched", duration_ms: 56_000, mb_recording_id: null }],
  more_by_artist: [],
  stats,
  overrides: ["title"],
  provenance: { title: "user" },
};
const server: ServerInfo = {
  name: "Jammie",
  version: "0.1.0",
  setup_required: false,
  features: {
    storage: "s3",
    ffmpeg: true,
    ytdlp: true,
    ytdlp_version: "2026.01.01",
    spotify: true,
    soundcloud: true,
    bandcamp: true,
    bandcamp_purchases: false,
    youtube: true,
    lastfm: false,
    lastfm_connected: false,
    acoustid: false,
    discogs: false,
    rym: false,
    folder_import: true,
  },
};
const device = {
  id: "d1",
  name: "Test browser",
  platform: "web",
  created_at: 1,
  last_seen_at: 1,
  last_ip: null,
  user_agent: null,
  current: true,
  online: true,
  settings: { stream_quality: "original" as const, offline_quality: "high" as const },
  pin_count: 0,
  sync_cursor: 0,
};
const me: Me = { username: "owner", device };
const home: HomeFeed = {
  recently_added: [album],
  random_albums: [album],
  recent: [],
  top_albums_month: [{ album, plays: 4, ms_played: 1 }],
  top_tracks_month: [{ track: track("t1", 1), plays: 4, ms_played: 1 }],
  rediscover: [],
  loved_tracks: [track("t2", 2)],
  mixes: [],
};

let authed = true;
function respond(path: string): [number, unknown] {
  const p = path.replace(/^\/api\/v1/, "").split("?")[0];
  if (p === "/server/info") return [200, server];
  if (p === "/auth/me") return authed ? [200, me] : [401, { error: { code: "unauthorized", message: "no" } }];
  if (p === "/browse/home") return [200, home];
  if (p === "/browse/random-albums") return [200, [album]];
  if (p === "/library/stats")
    return [200, { artists: 1, albums: 1, tracks: 2, file_sources: 2, remote_sources: 0, total_bytes: 1, total_duration_ms: 1, lossless_tracks: 2, needs_review: 0, pending_metadata: 0, plays: 3 }];
  if (p === "/albums/al1") return [200, albumDetail];
  if (p === "/albums") return [200, { items: [album], next_cursor: null, total: 1 }];
  if (p === "/albums/letters") return [200, { letters: [{ letter: "M", offset: 0 }] }];
  if (p === "/metadata/review") return [200, []];
  if (p === "/playlists") return [200, []];
  if (p === "/sync/changes") return [200, { changes: [], cursor: 0, has_more: false }];
  if (p === "/sync/pins") return [200, { pins: [], tracks: [], total_bytes: 0 }];
  if (p === "/sync/push") return [200, { results: [], cursor: 0 }];
  if (p === "/search")
    return [
      200,
      {
        query: { terms: ["kino"], phrases: [], filters: [{ field: "genre", op: "=", value: "shoegaze", negated: false }], sort: null, warnings: [] },
        top: { kind: "album", id: "al1" },
        artists: [],
        albums: [album],
        tracks: [track("t2", 2)],
        playlists: [],
        genres: [],
        tags: [],
        fuzzy: false,
        took_ms: 3,
      },
    ];
  return [404, { error: { code: "not_found", message: `no fixture for ${p}` } }];
}

beforeAll(() => {
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, onchange: null, dispatchEvent: () => false })) as typeof window.matchMedia;
  class RO {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  globalThis.ResizeObserver = RO as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver = RO as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = function () {} as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = function () {};
  globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.pathname : input.url;
    const [status, body] = respond(url);
    return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
  }) as typeof fetch;
});

let root: Root | null = null;
let container: HTMLDivElement;
beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
});
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  container.remove();
});

async function render(path: string) {
  const { App } = await import("./App");
  const { queryClient } = await import("@/api/queryClient");
  queryClient.clear();
  await act(async () => {
    root = createRoot(container);
    root.render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={[path]}>
          <App />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  // Let bootstrap + queries settle.
  for (let i = 0; i < 10; i++) await act(async () => new Promise((r) => setTimeout(r, 20)));
}

describe("app smoke", () => {
  it("shows the login screen when not signed in", async () => {
    authed = false;
    const { useAuth } = await import("@/stores/auth");
    useAuth.setState({ status: "loading", me: null });
    await render("/");
    expect(container.textContent).toContain("Sign in to Jammie");
    authed = true;
  });

  it("renders home with library content", async () => {
    const { useAuth } = await import("@/stores/auth");
    useAuth.setState({ status: "loading" });
    await render("/");
    expect(container.textContent).toContain("Recently added");
    expect(container.textContent).toContain("ラブレス");
  });

  it("renders an album page with tracks, missing tracks and metadata", async () => {
    await render("/albums/al1");
    const text = container.textContent ?? "";
    expect(text).toContain("Only Shallow");
    expect(text).toContain("Кино");
    expect(text).toContain("Missing tracks");
    expect(text).toContain("shoegaze");
    expect(text).toContain("Creation");
  });

  it("renders search results with parsed query chips", async () => {
    await render("/search?q=kino%20genre:shoegaze");
    const text = container.textContent ?? "";
    expect(text).toContain("Understood as");
    expect(text).toContain("genre:shoegaze");
    expect(text).toContain("Top result");
    // Library and online by default; online gets only the free text (no genre: filter).
    expect(text).toContain("In your library");
    expect(container.querySelector('[aria-label="Where to search"]')?.querySelectorAll('[aria-pressed="true"]')).toHaveLength(2);
  });

  it("searches only the library or only online when asked", async () => {
    await render("/search?tab=library&q=kino");
    expect(container.textContent).not.toContain("In your library");
    expect(container.querySelector('[aria-label="Where to search"]')?.querySelectorAll('[aria-pressed="true"]')).toHaveLength(1);
  });

  it("renders the albums list", async () => {
    await render("/albums");
    expect(container.textContent).toContain("Albums");
  });

  // Every other route mounts (unknown endpoints answer 404 → error states must render, not crash).
  it.each([
    "/artists",
    "/songs",
    "/artists/ar1",
    "/tracks/t1",
    "/genres",
    "/tags",
    "/playlists",
    "/playlists/p1",
    "/radio",
    "/discover",
    "/stats",
    "/history",
    "/activity",
    "/import",
    "/review",
    "/duplicates",
    "/downloads",
    "/settings",
    "/search?tab=remote&q=test",
    "/remote/youtube/albums/x",
    "/nope",
  ])("mounts %s", async (path) => {
    const errors: unknown[] = [];
    const onError = (e: ErrorEvent) => errors.push(e.error);
    window.addEventListener("error", onError);
    await render(path);
    window.removeEventListener("error", onError);
    expect(errors).toEqual([]);
    expect(container.querySelector("main")).not.toBeNull();
  });
});
