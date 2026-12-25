// On the Jammie server's pages only: lets the settings page see this extension and hand it a
// token ("Link" in Settings → Library).
(() => {
  const MSG = "jammie-extension";
  const tell = (status) => window.postMessage({ type: MSG, ...status }, location.origin);
  const status = () => chrome.runtime.sendMessage({ kind: "status" }).then(tell, () => {});
  window.addEventListener("message", (e) => {
    if (e.source !== window || e.origin !== location.origin) return;
    if (e.data?.type === `${MSG}-ping`) void status();
    if (e.data?.type === `${MSG}-token` && typeof e.data.token === "string") {
      chrome.runtime.sendMessage({ kind: "token", token: e.data.token }).then(tell, () => {});
    }
  });
  void status();
})();
