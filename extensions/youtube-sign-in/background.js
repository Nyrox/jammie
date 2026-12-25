// Sends this browser's YouTube cookies to a Jammie server whenever they change (and every few
// hours), so yt-dlp on the server always has a current sign-in. The server keeps only the
// YouTube and Google cookies it needs.

const DOMAINS = ["youtube.com", "google.com"];
const SYNC_ALARM = "sync";
const PERIODIC_ALARM = "periodic";

async function config() {
  return chrome.storage.local.get(["server", "token", "sent", "syncedAt", "error"]);
}

/** Every YouTube and Google cookie, in the Netscape cookies.txt format yt-dlp reads. */
async function cookiesTxt() {
  const all = (await Promise.all(DOMAINS.map((domain) => chrome.cookies.getAll({ domain })))).flat();
  const seen = new Set();
  const lines = ["# Netscape HTTP Cookie File"];
  for (const c of all) {
    const key = `${c.domain}\t${c.path}\t${c.name}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const domain = c.hostOnly ? c.domain : c.domain.startsWith(".") ? c.domain : `.${c.domain}`;
    lines.push(
      [
        (c.httpOnly ? "#HttpOnly_" : "") + domain,
        c.hostOnly ? "FALSE" : "TRUE",
        c.path,
        c.secure ? "TRUE" : "FALSE",
        Math.floor(c.expirationDate ?? 0),
        c.name,
        c.value,
      ].join("\t"),
    );
  }
  return lines.join("\n") + "\n";
}

/** Upload the cookies if they changed (or `force`). */
async function sync(force = false) {
  const { server, token, sent } = await config();
  if (!server || !token) return;
  const body = await cookiesTxt();
  if (!force && body === sent) return;
  if (!/\byoutube\.com\b/.test(body)) {
    await chrome.storage.local.set({ error: "Not signed in to YouTube in this browser" });
    return;
  }
  try {
    const res = await fetch(`${server}/api/v1/settings`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
      body: JSON.stringify({ youtube_cookies: body }),
    });
    if (res.status === 401) {
      await chrome.storage.local.set({ token: null, error: "Unlinked by the server: link again in Jammie's settings" });
      return;
    }
    if (!res.ok) throw new Error(`HTTP ${res.status}: ${(await res.text()).slice(0, 200)}`);
    await chrome.storage.local.set({ sent: body, syncedAt: Date.now(), error: null });
  } catch (e) {
    await chrome.storage.local.set({ error: `Couldn't reach the server: ${e.message ?? e}` });
  }
}

/** Show the extension in Jammie's settings: a content script on the server's pages. */
async function registerLink(server) {
  try {
    await chrome.scripting.unregisterContentScripts({ ids: ["jammie-link"] });
  } catch {
    /* not registered */
  }
  if (!server) return;
  await chrome.scripting.registerContentScripts([
    { id: "jammie-link", matches: [`${server}/*`], js: ["link.js"], runAt: "document_idle", persistAcrossSessions: true },
  ]);
}

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  (async () => {
    if (msg?.kind === "status") {
      const { token, syncedAt, error } = await config();
      reply({ linked: !!token, syncedAt: syncedAt ?? null, error: error ?? null });
    } else if (msg?.kind === "token" && sender.tab && typeof msg.token === "string") {
      // Only from the server's own pages (where link.js runs).
      const { server } = await config();
      if (!server || !sender.url?.startsWith(`${server}/`)) return reply({ ok: false });
      await chrome.storage.local.set({ token: msg.token, sent: null, error: null });
      await sync(true);
      const { syncedAt, error } = await config();
      reply({ linked: true, syncedAt: syncedAt ?? null, error: error ?? null });
    } else if (msg?.kind === "server") {
      await chrome.storage.local.set({ server: msg.server, token: null, sent: null, syncedAt: null, error: null });
      await registerLink(msg.server);
      reply({ ok: true });
    } else if (msg?.kind === "sync") {
      await sync(true);
      reply(await config());
    }
  })();
  return true;
});

chrome.cookies.onChanged.addListener(({ cookie }) => {
  if (DOMAINS.some((d) => cookie.domain === d || cookie.domain.endsWith(`.${d}`))) {
    // Cookies change in bursts: send once things settle.
    chrome.alarms.create(SYNC_ALARM, { delayInMinutes: 1 });
  }
});

chrome.alarms.onAlarm.addListener((a) => {
  if (a.name === SYNC_ALARM) void sync();
  if (a.name === PERIODIC_ALARM) void sync(true);
});

function setup() {
  chrome.alarms.create(PERIODIC_ALARM, { periodInMinutes: 360 });
  void sync();
}
chrome.runtime.onInstalled.addListener(setup);
chrome.runtime.onStartup.addListener(setup);
chrome.action.onClicked.addListener(() => chrome.runtime.openOptionsPage());
