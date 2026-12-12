import { describe, expect, it, vi } from "vitest";
import type { QuickConnectStatus } from "@/api/types";
import { callbackOutcome, cookiesTxtProblem, inspectCookiesTxt, pollQuickConnect, redirectUriProblem, withoutCallbackParams } from "./oauth";

describe("sign-in callback outcome", () => {
  it("reads connected and error results", () => {
    expect(callbackOutcome("?spotify=connected")).toEqual({ service: "spotify", ok: true, message: "Spotify connected" });
    const err = callbackOutcome("?soundcloud=error&reason=invalid_state");
    expect(err?.ok).toBe(false);
    expect(err?.service).toBe("soundcloud");
    expect(err?.message).toContain("Couldn't connect SoundCloud");
    expect(err?.message).toContain("expired");
    expect(callbackOutcome("?lastfm=error")?.message).toContain("Something went wrong");
    expect(callbackOutcome("?lastfm=error&reason=weird")?.message).toContain("weird");
    expect(callbackOutcome("?tab=x")).toBeNull();
    expect(callbackOutcome("")).toBeNull();
  });

  it("strips the callback parameters only", () => {
    expect(withoutCallbackParams("?spotify=error&reason=access_denied")).toBe("");
    expect(withoutCallbackParams("?lastfm=connected&tab=x")).toBe("?tab=x");
  });
});

describe("redirect URI checks", () => {
  it("knows Spotify's rules", () => {
    expect(redirectUriProblem("spotify", "https://music.example.org/api/v1/integrations/spotify/callback")).toBeNull();
    expect(redirectUriProblem("spotify", "http://127.0.0.1:8080/api/v1/integrations/spotify/callback")).toBeNull();
    expect(redirectUriProblem("spotify", "http://[::1]:8080/cb")).toBeNull();
    expect(redirectUriProblem("spotify", "http://localhost:8080/cb")).toContain("localhost");
    expect(redirectUriProblem("spotify", "http://192.168.1.5:8080/cb")).toContain("HTTPS");
    expect(redirectUriProblem("soundcloud", "http://192.168.1.5:8080/cb")).toBeNull();
    expect(redirectUriProblem("lastfm", "not a url")).toContain("JAMMIE_PUBLIC_URL");
  });
});

describe("cookies.txt", () => {
  it("counts YouTube cookies", () => {
    const txt = [
      "# Netscape HTTP Cookie File",
      ".youtube.com\tTRUE\t/\tTRUE\t1800000000\tPREF\tx",
      "#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1800000000\tLOGIN_INFO\ty",
      ".google.com\tTRUE\t/\tTRUE\t1800000000\tSID\tz",
      ".example.org\tTRUE\t/\tFALSE\t0\ta\tb",
      "garbage line",
    ].join("\r\n");
    const s = inspectCookiesTxt(txt);
    expect(s).toEqual({ cookies: 4, youtube: 3 });
    expect(cookiesTxtProblem(s)).toBeNull();
    expect(cookiesTxtProblem(inspectCookiesTxt("SID=1; HSID=2"))).toContain("isn't a cookies.txt");
    expect(cookiesTxtProblem(inspectCookiesTxt(".example.org\tTRUE\t/\tFALSE\t0\ta\tb"))).toContain("no youtube.com cookies");
  });
});

describe("Quick Connect polling", () => {
  const st = (state: QuickConnectStatus["state"], token: string | null = null): QuickConnectStatus => ({
    state,
    access_token: token,
    user_id: null,
    user_name: null,
  });
  const noSleep = () => Promise.resolve();

  it("polls until authorized", async () => {
    const answers = [st("pending"), st("pending"), st("authorized", "tok")];
    const status = vi.fn(() => Promise.resolve(answers.shift()!));
    const onPending = vi.fn();
    const r = await pollQuickConnect(status, { sleep: noSleep, onPending });
    expect(r.access_token).toBe("tok");
    expect(status).toHaveBeenCalledTimes(3);
    expect(onPending).toHaveBeenCalledTimes(2);
  });

  it("stops on expiry and tolerates transient errors", async () => {
    let n = 0;
    const status = () => (++n <= 2 ? Promise.reject(new Error("offline")) : Promise.resolve(st("expired")));
    expect((await pollQuickConnect(status, { sleep: noSleep })).state).toBe("expired");
    const failing = () => Promise.reject(new Error("down"));
    await expect(pollQuickConnect(failing, { sleep: noSleep })).rejects.toThrow("down");
  });

  it("can be cancelled", async () => {
    const ctl = new AbortController();
    const status = vi.fn(() => Promise.resolve(st("pending")));
    const p = pollQuickConnect(status, { intervalMs: 10_000, signal: ctl.signal });
    await Promise.resolve();
    ctl.abort();
    await expect(p).rejects.toThrow("Aborted");
  });
});
