// Pure helpers for the integration sign-in flows (kept free of React so they are unit-testable).

import type { QuickConnectStatus } from "@/api/types";

export type OauthService = "spotify" | "soundcloud" | "lastfm";

export const SERVICE_LABELS: Record<OauthService, string> = {
  spotify: "Spotify",
  soundcloud: "SoundCloud",
  lastfm: "Last.fm",
};

const SERVICES = Object.keys(SERVICE_LABELS) as OauthService[];

/** Reasons the server puts in `?<service>=error&reason=…` after a sign-in callback. */
const REASONS: Record<string, string> = {
  not_signed_in: "You weren't signed in to Jammie in this browser when the service sent you back. Sign in and try again.",
  invalid_state: "The sign-in link expired or was started in another browser or tab. Start again from here.",
  access_denied: "Access was not granted.",
  provider_error: "The service reported an error. Check the app settings (especially the redirect URI) and try again.",
  missing_code: "The service didn't send an authorization code back.",
  not_configured: "The app credentials are missing. Save them first.",
  exchange_failed: "The service rejected the sign-in. Check the client ID (and secret) and that the redirect URI matches exactly.",
  account_failed: "Signed in, but Jammie couldn't read the account details.",
  storage_failed: "Signed in, but Jammie couldn't save the tokens.",
};

export interface CallbackOutcome {
  service: OauthService;
  ok: boolean;
  message: string;
}

/** Read the result of a sign-in callback from the page's query string, if there is one. */
export function callbackOutcome(search: string): CallbackOutcome | null {
  const q = new URLSearchParams(search);
  for (const service of SERVICES) {
    const v = q.get(service);
    if (v === "connected") return { service, ok: true, message: `${SERVICE_LABELS[service]} connected` };
    if (v === "error") {
      const reason = q.get("reason") ?? "";
      const detail = REASONS[reason] ?? (reason ? `Error: ${reason}.` : "Something went wrong.");
      return { service, ok: false, message: `Couldn't connect ${SERVICE_LABELS[service]}. ${detail}` };
    }
  }
  return null;
}

/** The query string without the callback parameters (to clean up the address bar). */
export function withoutCallbackParams(search: string): string {
  const q = new URLSearchParams(search);
  for (const s of SERVICES) q.delete(s);
  q.delete("reason");
  const rest = q.toString();
  return rest ? `?${rest}` : "";
}

/**
 * Known problems with a redirect URI. Spotify only accepts HTTPS, except for loopback IP
 * literals (`http://127.0.0.1:PORT`, `http://[::1]:PORT`); `localhost` is rejected.
 */
export function redirectUriProblem(service: OauthService, uri: string): string | null {
  let u: URL;
  try {
    u = new URL(uri);
  } catch {
    return "This isn't a valid URL. Set JAMMIE_PUBLIC_URL on the server.";
  }
  if (service !== "spotify" || u.protocol === "https:") return null;
  if (u.hostname === "127.0.0.1" || u.hostname === "[::1]") return null;
  if (u.hostname === "localhost")
    return "Spotify doesn't accept “localhost”. Open Jammie as http://127.0.0.1:<port> instead, or set JAMMIE_PUBLIC_URL to an HTTPS address.";
  return "Spotify only accepts HTTPS redirect URIs (or http://127.0.0.1). Set JAMMIE_PUBLIC_URL to Jammie's HTTPS address.";
}

export interface CookiesTxtSummary {
  /** Cookie lines in Netscape format. */
  cookies: number;
  /** Of which for youtube.com / google.com. */
  youtube: number;
}

const YT_DOMAINS = ["youtube.com", "youtu.be", "youtube-nocookie.com", "google.com"];

/** Inspect a cookies.txt before uploading (the server validates and filters again). */
export function inspectCookiesTxt(text: string): CookiesTxtSummary {
  let cookies = 0;
  let youtube = 0;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.startsWith("#HttpOnly_") ? raw.slice("#HttpOnly_".length) : raw;
    if (!line.trim() || line.startsWith("#")) continue;
    const f = line.split("\t");
    if (f.length !== 7 || !f[0] || !f[5]) continue;
    cookies++;
    const domain = f[0].replace(/^\./, "").toLowerCase();
    if (YT_DOMAINS.some((d) => domain === d || domain.endsWith(`.${d}`))) youtube++;
  }
  return { cookies, youtube };
}

/** Human message for a cookies.txt summary, or an error when it can't be used. */
export function cookiesTxtProblem(s: CookiesTxtSummary): string | null {
  if (s.cookies === 0) return "That isn't a cookies.txt file (Netscape format, one cookie per line).";
  if (s.youtube === 0) return "The file has no youtube.com cookies. Export them while signed in to YouTube.";
  return null;
}

export interface PollOptions {
  intervalMs?: number;
  signal?: AbortSignal;
  /** Called after each poll that is still pending. */
  onPending?: () => void;
  sleep?: (ms: number, signal?: AbortSignal) => Promise<void>;
}

function defaultSleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const t = setTimeout(resolve, ms);
    signal?.addEventListener("abort", () => {
      clearTimeout(t);
      reject(new DOMException("Aborted", "AbortError"));
    });
  });
}

/**
 * Poll a Jellyfin Quick Connect sign-in until it is approved or expires. Transient errors
 * (network hiccups) are retried; three in a row give up. Rejects with an `AbortError` when
 * `signal` aborts.
 */
export async function pollQuickConnect(status: () => Promise<QuickConnectStatus>, opts: PollOptions = {}): Promise<QuickConnectStatus> {
  const { intervalMs = 2000, signal, onPending, sleep = defaultSleep } = opts;
  let failures = 0;
  for (;;) {
    if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
    try {
      const s = await status();
      failures = 0;
      if (s.state !== "pending") return s;
      onPending?.();
    } catch (e) {
      if (++failures >= 3) throw e;
    }
    await sleep(intervalMs, signal);
  }
}
