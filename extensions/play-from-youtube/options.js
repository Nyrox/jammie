const $ = (id) => document.getElementById(id);
const YOUTUBE = ["https://www.youtube.com/*", "https://music.youtube.com/*"];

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

const pattern = (server) => {
  const u = new URL(server);
  return `${u.protocol}//${u.hostname}/*`;
};

function status(text, cls = "muted") {
  $("status").className = cls;
  $("status").textContent = text;
}

async function render() {
  const st = await browser.storage.local.get({ server: "", focus: true, pause: true });
  if (!$("server").value) $("server").value = st.server;
  $("focus").checked = st.focus;
  $("pause").checked = st.pause;
  if (!st.server) return status("Enter your Jammie address to start.");
  const ok = await browser.permissions.contains({ origins: [pattern(st.server), ...YOUTUBE] });
  if (ok) status(`Ready: songs open in ${st.server}.`, "ok");
  else status("Press Save and allow access to finish setting up.", "err");
}

$("save").addEventListener("click", async () => {
  const server = origin($("server").value);
  if (!server) return status("That isn't a web address.", "err");
  // Asked from this click: access to the Jammie tab (to hand it the songs) and to YouTube.
  const granted = await browser.permissions.request({ origins: [pattern(server), ...YOUTUBE] });
  await browser.storage.local.set({ server });
  $("server").value = server;
  if (!granted) return status("Without access the extension can't reach your Jammie tab.", "err");
  void render();
});

for (const key of ["focus", "pause"]) {
  $(key).addEventListener("change", () => browser.storage.local.set({ [key]: $(key).checked }));
}

void render();
