// Integrations settings: connected accounts, redirect URIs and the toast after a sign-in callback.
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RedirectUris, Settings } from "@/api/types";

const toast = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

const uris = vi.hoisted(() => ({
  current: {
    spotify: "http://localhost:8080/api/v1/integrations/spotify/callback",
    lastfm: "http://localhost:8080/api/v1/integrations/lastfm/callback",
    from_public_url: false,
  } as RedirectUris,
}));
vi.mock("@/api/endpoints", () => ({
  api: {
    integrations: {
      redirectUris: () => Promise.resolve(uris.current),
      test: () => Promise.resolve({ ok: true, message: "ok" }),
    },
    settings: { patch: () => Promise.reject(new Error("not in this test")) },
  },
}));

vi.mock("@/stores/auth", () => {
  const state = { server: null, refreshServer: () => Promise.resolve() };
  const useAuth = Object.assign((sel: (s: typeof state) => unknown) => sel(state), { getState: () => state });
  return { useAuth };
});

const { IntegrationsSection } = await import("./Integrations");

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function settings(): Settings {
  return {
    library: {
      auto_identify: true,
      auto_apply_threshold: 0.8,
      source_priority: [],
      download_format: "best",
      fetch_artist_images: true,
      online_metadata: true,
      discography_refresh_days: 14,
      discography_find_sources: true,
    },
    playback: { transcode_codec: "opus", high_kbps: 192, medium_kbps: 128, low_kbps: 64 },
    radio_defaults: {} as Settings["radio_defaults"],
    integrations: {
      spotify: { client_id: "abc", client_secret_set: false, account: { name: "Marko", connected_at: 1_700_000_000_000, expires_at: null } },
      soundcloud: { oauth_token_set: false },
      bandcamp: { identity_cookie_set: true, fan_username: "marko-fan" },
      youtube: { cookies_set: false },
      lastfm: { api_key: "k", api_secret_set: true, username: null, scrobble: true, sync_loved: true },
      acoustid: { api_key_set: false },
      discogs: { token_set: false },
      rym: { enabled: false, cookie_set: false, min_interval_secs: 15 },
      discord: { mode: "off", app_id: null, custom: null },
    },
  };
}

let container: HTMLDivElement;
let root: Root;
let location = "";

function Where() {
  const l = useLocation();
  location = `${l.pathname}${l.search}`;
  return null;
}

async function render(path: string, s: Settings = settings()) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  await act(async () => {
    root.render(
      <QueryClientProvider client={qc}>
        <MemoryRouter key={path} initialEntries={[path]}>
          <Routes>
            <Route
              path="/settings/:section"
              element={
                <>
                  <IntegrationsSection s={s} />
                  <Where />
                </>
              }
            />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn(); // not implemented by jsdom
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  toast.success.mockClear();
  toast.error.mockClear();
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("IntegrationsSection", () => {
  it("shows connected accounts and the redirect URIs to register", async () => {
    await render("/settings/integrations");
    const text = container.textContent ?? "";
    expect(text).toContain("Connected as Marko");
    expect(text).toContain("marko-fan");
    // SoundCloud works without setup (said in its tooltip); the account is a pasted session token.
    const tips = [...container.querySelectorAll("[role=img][title]")].map((e) => e.getAttribute("title") ?? "");
    expect(tips.some((t) => t.includes("work without any setup"))).toBe(true);
    expect(text).toContain("Connect your account (optional)");
    expect(text).toContain("oauth_token");
    expect(text).not.toContain("Connect SoundCloud");
    expect(text).toContain("Connect Last.fm");
    const inputs = [...container.querySelectorAll("input[readonly]")].map((i) => (i as HTMLInputElement).value);
    expect(inputs).toContain(uris.current.lastfm);
    expect(inputs).not.toContain(uris.current.spotify); // connected: no setup steps
    expect(text).toContain("JAMMIE_PUBLIC_URL");
    expect(toast.success).not.toHaveBeenCalled();
  });

  it("warns about redirect URIs Spotify rejects", async () => {
    const s = settings();
    s.integrations.spotify.account = null;
    await render("/settings/integrations", s);
    expect(container.textContent).toContain("Spotify doesn't accept “localhost”");
  });

  it("toasts the callback result and cleans up the address", async () => {
    await render("/settings/integrations?spotify=connected");
    expect(toast.success).toHaveBeenCalledWith("Spotify connected");
    expect(location).toBe("/settings/integrations");

    await render("/settings/integrations?lastfm=error&reason=access_denied");
    expect(toast.error).toHaveBeenCalledTimes(1);
    expect(toast.error.mock.calls[0][0]).toContain("Couldn't connect Last.fm");
    expect(location).toBe("/settings/integrations");
  });
});
