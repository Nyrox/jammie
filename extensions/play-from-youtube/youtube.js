// On YouTube and YouTube Music: a "Play in Jammie" button. On a mix or playlist it sends every
// song in the list (read off the page: personal mixes can't be shared by link), starting at the
// one playing; otherwise just the song.
(() => {
  const MUSIC = location.hostname === "music.youtube.com";
  const SVG = "http://www.w3.org/2000/svg";

  /** Jammie's note. */
  function icon() {
    const svg = document.createElementNS(SVG, "svg");
    for (const [k, v] of [["viewBox", "0 0 64 64"], ["width", "20"], ["height", "20"], ["aria-hidden", "true"]]) svg.setAttribute(k, v);
    const path = document.createElementNS(SVG, "path");
    path.setAttribute("d", "M40 14v24.5a8 8 0 1 1-4-6.93V20l-12 3v19.5a8 8 0 1 1-4-6.93V19l20-5z");
    path.setAttribute("fill", "currentColor");
    svg.append(path);
    return svg;
  }

  const text = (el) => el?.textContent?.replace(/\s+/g, " ").trim() || undefined;
  /** Text of a YouTube "runs" object. Page objects are read field by field: their methods can't
   *  be called with this script's callbacks. */
  const runsText = (t) => {
    if (!t) return undefined;
    if (typeof t.simpleText === "string") return t.simpleText.trim() || undefined;
    let s = "";
    for (let i = 0; i < (t.runs?.length ?? 0); i++) s += t.runs[i]?.text ?? "";
    return s.trim() || undefined;
  };
  /** Polymer's data for an element (Firefox lets content scripts see it through wrappedJSObject). */
  const dataOf = (el) => {
    try {
      return (el.wrappedJSObject ?? el).data ?? (el.wrappedJSObject ?? el).__data?.data ?? null;
    } catch {
      return null;
    }
  };

  function durationMs(s) {
    if (!s) return undefined;
    const parts = s.trim().split(":").map(Number);
    if (parts.length < 2 || parts.some((n) => !Number.isFinite(n))) return undefined;
    return parts.reduce((acc, n) => acc * 60 + n, 0) * 1000;
  }

  function videoIdFromHref(href) {
    try {
      const u = new URL(href, location.origin);
      return u.searchParams.get("v") ?? u.pathname.match(/^\/shorts\/([\w-]{11})/)?.[1] ?? null;
    } catch {
      return null;
    }
  }

  const params = () => new URLSearchParams(location.search);
  const currentId = () => params().get("v") ?? location.pathname.match(/^\/shorts\/([\w-]{11})/)?.[1] ?? null;

  // ---- youtube.com -------------------------------------------------------------------------

  /** The songs of the playlist or mix beside the video, in order. */
  function ytList() {
    const list = params().get("list");
    if (!list) return [];
    const items = [];
    const seen = new Set();
    for (const row of document.querySelectorAll("ytd-playlist-panel-video-renderer")) {
      const a = row.querySelector("a#wc-endpoint, a[href*='watch?v=']");
      const href = a?.getAttribute("href") ?? "";
      // Stale panels of a previous list stay in the page, hidden.
      if (!href.includes(`list=${list}`)) continue;
      const id = videoIdFromHref(href);
      if (!id || seen.has(id)) continue;
      seen.add(id);
      const d = dataOf(row);
      items.push({
        id,
        title: text(row.querySelector("#video-title")) ?? runsText(d?.title),
        artist: text(row.querySelector("#byline")) ?? runsText(d?.shortBylineText),
        durationMs: durationMs(
          text(row.querySelector("ytd-thumbnail-overlay-time-status-renderer #text, badge-shape .yt-badge-shape__text, badge-shape")) ?? runsText(d?.lengthText),
        ),
      });
    }
    return items;
  }

  function ytSong() {
    const id = currentId();
    if (!id) return null;
    const meta = document.querySelector("ytd-watch-metadata");
    return {
      id,
      title: text(meta?.querySelector("h1")) ?? document.title.replace(/^\(\d+\)\s*/, "").replace(/ - YouTube$/, ""),
      artist: text(meta?.querySelector("#owner #channel-name a, ytd-channel-name a")),
    };
  }

  // ---- music.youtube.com -------------------------------------------------------------------

  /** The play queue (the mix or playlist being played), in order. */
  function ytmList() {
    const queue = document.querySelector("ytmusic-player-queue");
    if (!queue) return [];
    const items = [];
    const seen = new Set();
    for (const el of queue.querySelectorAll("#contents > ytmusic-player-queue-item, #contents > ytmusic-playlist-panel-video-wrapper-renderer")) {
      const raw = dataOf(el);
      const d = raw?.primaryRenderer?.playlistPanelVideoRenderer ?? raw?.counterpart?.[0]?.counterpartRenderer?.playlistPanelVideoRenderer ?? raw;
      const id = d?.videoId;
      if (!id || seen.has(id)) continue;
      seen.add(id);
      items.push({
        id,
        title: runsText(d.title) ?? text(el.querySelector(".song-title")),
        artist: runsText(d.shortBylineText) ?? text(el.querySelector(".byline")),
        durationMs: durationMs(runsText(d.lengthText) ?? text(el.querySelector(".duration"))),
        selected: !!d.selected || el.hasAttribute("selected"),
      });
    }
    return items;
  }

  function ytmSong() {
    const id = currentId();
    if (!id) return null;
    const bar = document.querySelector("ytmusic-player-bar");
    return { id, title: text(bar?.querySelector(".title")), artist: text(bar?.querySelector(".byline a")) };
  }

  // ---- common ------------------------------------------------------------------------------

  /** What to send: `what` is "mix", "song" or "auto" (the mix if there is one). */
  function collect(what) {
    const list = what === "song" ? [] : MUSIC ? ytmList() : ytList();
    const song = MUSIC ? ytmSong() : ytSong();
    if (list.length > 1 || (what === "mix" && list.length)) {
      const cur = currentId();
      let start = list.findIndex((it) => it.selected);
      if (start < 0) start = Math.max(0, list.findIndex((it) => it.id === cur));
      return { items: list.map(({ selected: _, ...it }) => it), start };
    }
    return song ? { items: [song], start: 0 } : null;
  }

  async function run(what, button) {
    const picked = collect(what);
    if (!picked) return flash(button, "Nothing to play here", true);
    const label = picked.items.length > 1 ? `${picked.items.length} songs` : "song";
    setLabel(button, `Sending ${label}…`);
    let res;
    try {
      res = await browser.runtime.sendMessage({ kind: "open", ...picked });
    } catch (e) {
      res = { ok: false, error: String(e?.message ?? e) };
    }
    if (res?.ok) {
      const { pause } = await browser.runtime.sendMessage({ kind: "settings" });
      if (pause) document.querySelectorAll("video").forEach((v) => v.pause());
      flash(button, picked.items.length > 1 ? `Playing ${label} in Jammie` : "Playing in Jammie");
    } else {
      flash(button, res?.error ?? "Couldn't open Jammie", true);
    }
  }

  // ---- buttons -----------------------------------------------------------------------------

  function setLabel(button, s) {
    const el = button?.querySelector(".jammie-label");
    // Only on change: the page observer would see every write and run again.
    if (el && el.textContent !== s) el.textContent = s;
  }

  function flash(button, s, error = false) {
    if (!button) {
      if (error) console.warn("[Jammie]", s);
      return;
    }
    setLabel(button, s);
    button.classList.toggle("jammie-error", error);
    button.dataset.flash = "1";
    setTimeout(() => {
      delete button.dataset.flash;
      button.classList.remove("jammie-error");
      refresh();
    }, 3000);
  }

  function makeButton(id, what, extraClass = "") {
    const b = document.createElement("button");
    b.id = id;
    b.type = "button";
    b.className = `jammie-btn ${extraClass}`;
    b.title = "Play in Jammie (replaces Jammie's queue)";
    const labelEl = document.createElement("span");
    labelEl.className = "jammie-label";
    b.append(icon(), labelEl);
    b.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      void run(typeof what === "function" ? what() : what, b);
    });
    return b;
  }

  function place(id, host, what, { prepend = true, extraClass = "" } = {}) {
    if (!host) return null;
    let b = document.getElementById(id);
    if (b && b.parentElement === host) return b;
    b?.remove();
    b = makeButton(id, what, extraClass);
    if (prepend) host.prepend(b);
    else host.append(b);
    return b;
  }

  function label(id, s) {
    const b = document.getElementById(id);
    if (b && !b.dataset.flash) setLabel(b, s);
  }

  function refresh() {
    if (MUSIC) {
      place("jammie-ytm", document.querySelector("ytmusic-player-bar .right-controls-buttons"), "auto", { extraClass: "jammie-ytm" });
      const n = ytmList().length;
      label("jammie-ytm", n > 1 ? "Queue in Jammie" : "Jammie");
      return;
    }
    if (!location.pathname.startsWith("/watch")) {
      document.getElementById("jammie-watch")?.remove();
      document.getElementById("jammie-panel")?.remove();
      return;
    }
    const meta = document.querySelector("ytd-watch-metadata");
    // Next to Like and Share.
    place("jammie-watch", meta?.querySelector("#top-level-buttons-computed") ?? meta?.querySelector("#actions-inner"), "auto");
    const n = ytList().length;
    label("jammie-watch", n > 1 ? "Play mix in Jammie" : "Play in Jammie");
    // On a mix, the list's own header gets one too: in its actions row, left of the ⋮ menu.
    const panel = n > 1 ? [...document.querySelectorAll("ytd-playlist-panel-renderer")].find((p) => p.offsetParent && p.querySelector("ytd-playlist-panel-video-renderer")) : null;
    const header = panel?.querySelector("#playlist-actions #start-actions") ?? panel?.querySelector("#header-contents");
    if (header) {
      place("jammie-panel", header, "mix", { prepend: false, extraClass: "jammie-small" });
      label("jammie-panel", `Play ${n} in Jammie`);
    } else document.getElementById("jammie-panel")?.remove();
  }

  let pending = 0;
  const schedule = () => {
    if (pending) return;
    pending = setTimeout(() => {
      pending = 0;
      refresh();
    }, 300);
  };
  new MutationObserver(schedule).observe(document.documentElement, { childList: true, subtree: true });
  document.addEventListener("yt-navigate-finish", schedule);
  schedule();

  browser.runtime.onMessage.addListener((msg) => {
    if (msg?.kind === "run") {
      const id = MUSIC ? "jammie-ytm" : "jammie-watch";
      void run(msg.what, document.getElementById(id));
      return Promise.resolve(true);
    }
    return undefined;
  });
})();
