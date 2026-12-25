// The Jammie browser extension (repo: extensions/youtube-sign-in/) keeps the server's YouTube cookies current. Its
// content script, on this server's pages only, answers these window messages.

import { useEffect, useState } from "react";
import { api } from "@/api/endpoints";

export interface ExtensionState {
  /** The extension is installed and pointed at this server. */
  present: boolean;
  linked: boolean;
  /** Last cookie upload (ms), if any. */
  syncedAt: number | null;
  error: string | null;
}

const MSG = "jammie-extension";

export function useExtension(): [ExtensionState, () => Promise<void>] {
  const [st, setSt] = useState<ExtensionState>({ present: false, linked: false, syncedAt: null, error: null });
  useEffect(() => {
    const on = (e: MessageEvent) => {
      if (e.source !== window || e.data?.type !== MSG) return;
      setSt({ present: true, linked: !!e.data.linked, syncedAt: e.data.syncedAt ?? null, error: e.data.error ?? null });
    };
    window.addEventListener("message", on);
    window.postMessage({ type: `${MSG}-ping` }, location.origin);
    return () => window.removeEventListener("message", on);
  }, []);
  const link = async () => {
    const { token } = await api.auth.extensionToken();
    window.postMessage({ type: `${MSG}-token`, token }, location.origin);
  };
  return [st, link];
}
