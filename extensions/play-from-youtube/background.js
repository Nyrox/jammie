// Hands YouTube songs and mixes to Jammie: finds a tab that already has Jammie open (or opens
// one), and posts the video ids into the page, which replaces its queue with them
// (web/src/lib/youtubeHandoff.ts).

const DEFAULTS = { server: "", focus: true, pause: true };

async function settings() {
  return { ...DEFAULTS, ...(await browser.storage.local.get(Object.keys(DEFAULTS))) };
}

/** The match pattern for a server origin (patterns don't take ports). */
function originPattern(server) {
  const u = new URL(server);
  return `${u.protocol}//${u.hostname}/*`;
}

/** The Jammie tab to use: one that's playing, else a loaded one, else the one used last. */
async function findJammieTab(server) {
  const tabs = (await browser.tabs.query({})).filter((t) => {
    try {
      return t.url && new URL(t.url).origin === server;
    } catch {
      return false;
    }
  });
  tabs.sort(
    (a, b) =>
      Number(!!b.audible) - Number(!!a.audible) ||
      Number(!a.discarded) - Number(!b.discarded) ||
      (b.lastAccessed ?? 0) - (a.lastAccessed ?? 0),
  );
  return tabs[0] ?? null;
}

/** Resolves once the tab has loaded (`fresh`: wait for a load that's starting now). */
function waitForLoad(tabId, fresh = false, timeoutMs = 30000) {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      browser.tabs.onUpdated.removeListener(on);
      resolve();
    };
    const on = (id, change) => {
      if (id === tabId && change.status === "complete") done();
    };
    const timer = setTimeout(done, timeoutMs);
    browser.tabs.onUpdated.addListener(on);
    if (!fresh) browser.tabs.get(tabId).then((t) => t.status === "complete" && done(), done);
  });
}

/**
 * Runs inside the Jammie tab: posts the songs to the page until it answers (the app may still
 * be loading, or waiting for sign-in). Resolves true once Jammie took them.
 */
function deliver(payload, timeoutMs) {
  return new Promise((resolve) => {
    const send = () => window.postMessage({ type: "jammie-open", ...payload }, location.origin);
    const finish = (ok) => {
      clearInterval(retry);
      clearTimeout(giveUp);
      window.removeEventListener("message", on);
      resolve(ok);
    };
    const on = (e) => {
      if (e.source !== window) return;
      const type = e.data?.type;
      if (type === "jammie-open-ack" && e.data.nonce === payload.nonce) finish(true);
      else if (type === "jammie-open-ready") send();
    };
    window.addEventListener("message", on);
    const retry = setInterval(send, 1000);
    const giveUp = setTimeout(() => finish(false), timeoutMs);
    send();
  });
}

/** Play `items` (from `start`) in Jammie. Returns `{ ok, error? }`. */
async function openInJammie(items, start) {
  const { server, focus } = await settings();
  if (!server) {
    await browser.runtime.openOptionsPage();
    return { ok: false, error: "Set your Jammie server in the extension's options first" };
  }
  if (!(await browser.permissions.contains({ origins: [originPattern(server)] }))) {
    await browser.runtime.openOptionsPage();
    return { ok: false, error: "Allow the extension to use your Jammie server (options page)" };
  }
  let tab = await findJammieTab(server);
  let loading;
  if (tab) {
    // An unloaded (discarded) tab can't run scripts until it's loaded again.
    if (tab.discarded) {
      loading = waitForLoad(tab.id, true);
      await browser.tabs.reload(tab.id);
    }
    if (focus) {
      await browser.tabs.update(tab.id, { active: true });
      await browser.windows.update(tab.windowId, { focused: true });
    }
  } else {
    tab = await browser.tabs.create({ url: `${server}/`, active: focus });
  }
  await (loading ?? waitForLoad(tab.id));
  const payload = { nonce: crypto.randomUUID(), start, items };
  try {
    const [res] = await browser.scripting.executeScript({ target: { tabId: tab.id }, func: deliver, args: [payload, 45000] });
    return res?.result ? { ok: true } : { ok: false, error: "Jammie didn't answer: is it signed in?" };
  } catch (e) {
    return { ok: false, error: `Couldn't reach the Jammie tab: ${e.message ?? e}` };
  }
}

function videoIdFrom(url) {
  try {
    const u = new URL(url);
    if (u.hostname === "youtu.be") return u.pathname.slice(1, 12) || null;
    if (!/(^|\.)youtube\.com$/.test(u.hostname)) return null;
    const shorts = u.pathname.match(/^\/shorts\/([\w-]{11})/);
    return shorts?.[1] ?? u.searchParams.get("v");
  } catch {
    return null;
  }
}

browser.runtime.onMessage.addListener((msg, sender) => {
  if (msg?.kind === "open" && Array.isArray(msg.items) && sender.tab) {
    return openInJammie(msg.items, msg.start ?? 0);
  }
  if (msg?.kind === "settings") return settings();
  return undefined;
});

// Toolbar button and context menus ask the YouTube page itself, so they work like its buttons.
async function runInPage(tab, what) {
  try {
    await browser.tabs.sendMessage(tab.id, { kind: "run", what });
  } catch {
    // Not a YouTube page (or it loaded before the extension).
    const id = videoIdFrom(tab.url ?? "");
    if (id) await openInJammie([{ id, title: tab.title?.replace(/ - YouTube( Music)?$/, "") }], 0);
    else await browser.runtime.openOptionsPage();
  }
}

browser.action.onClicked.addListener((tab) => void runInPage(tab, "auto"));

const YT_PAGES = ["https://www.youtube.com/*", "https://music.youtube.com/*"];
const YT_LINKS = ["https://www.youtube.com/watch*", "https://music.youtube.com/watch*", "https://www.youtube.com/shorts/*", "https://youtu.be/*"];

function setupMenus() {
  browser.contextMenus.removeAll().then(() => {
    browser.contextMenus.create({ id: "link", title: "Play song in Jammie", contexts: ["link"], targetUrlPatterns: YT_LINKS });
    browser.contextMenus.create({ id: "mix", title: "Play this mix in Jammie", contexts: ["page", "video"], documentUrlPatterns: YT_PAGES });
    browser.contextMenus.create({ id: "song", title: "Play this song in Jammie", contexts: ["page", "video"], documentUrlPatterns: YT_PAGES });
  });
}

browser.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === "link") {
    const id = videoIdFrom(info.linkUrl);
    if (id) void openInJammie([{ id, title: info.linkText?.trim() || undefined }], 0);
  } else if (tab && (info.menuItemId === "mix" || info.menuItemId === "song")) {
    void runInPage(tab, info.menuItemId);
  }
});

browser.runtime.onInstalled.addListener((d) => {
  setupMenus();
  if (d.reason === "install") void browser.runtime.openOptionsPage();
});
browser.runtime.onStartup.addListener(setupMenus);
