const $ = (id) => document.getElementById(id);

function origin(input) {
  let s = input.trim();
  if (!s) return "";
  if (!/^https?:\/\//i.test(s)) s = `https://${s}`;
  try {
    const u = new URL(s);
    return `${u.protocol}//${u.host}`;
  } catch {
    return "";
  }
}

async function render() {
  const st = await chrome.storage.local.get(["server", "token", "syncedAt", "error"]);
  if (st.server && !$("server").value) $("server").value = st.server;
  const el = $("status");
  el.className = st.error ? "err" : "muted";
  el.textContent = st.error
    ? st.error
    : !st.server
      ? ""
      : !st.token
        ? "Not linked yet: press Link in Jammie's settings."
        : st.syncedAt
          ? `Linked. Cookies sent ${new Date(st.syncedAt).toLocaleString()}.`
          : "Linked.";
  $("sync").hidden = !st.token;
}

$("connect").addEventListener("click", async () => {
  const server = origin($("server").value);
  if (!server) return;
  // Permission to talk to the server (asked from this click).
  const granted = await chrome.permissions.request({ origins: [`${server}/*`] });
  if (!granted) return;
  await chrome.runtime.sendMessage({ kind: "server", server });
  await chrome.tabs.create({ url: `${server}/settings#library` });
  void render();
});

$("sync").addEventListener("click", async () => {
  await chrome.runtime.sendMessage({ kind: "sync" });
  void render();
});

chrome.storage.onChanged.addListener(() => void render());
void render();
