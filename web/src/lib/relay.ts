// Connection sharing (Settings → Downloads): the Android and desktop apps lend their connection
// to the server's YouTube downloads, which YouTube blocks from datacenter addresses. The app's
// native side holds the connection; this only tells it when to.

import { registerPlugin } from "@capacitor/core";
import { api } from "@/api/endpoints";
import { relayUrl } from "@/api/urls";
import { authToken, isNative } from "@/lib/native";
import { useAuth } from "@/stores/auth";
import { useUi } from "@/stores/ui";

interface RelayPlugin {
  start(o: { url: string; token: string }): Promise<void>;
  stop(): Promise<void>;
}
const Relay = registerPlugin<RelayPlugin>("Relay");

/** The desktop app's host (a WebView2 window with an IPC channel). */
function desktopHost(): { postMessage(m: string): void } | null {
  const ipc = (window as unknown as { ipc?: { postMessage?: unknown } }).ipc;
  return ipc && typeof ipc.postMessage === "function" ? (ipc as { postMessage(m: string): void }) : null;
}

/** Whether this app can share its connection (the Android or desktop app, not a browser). */
export const canShareConnection = (): boolean => isNative || desktopHost() !== null;

let refresh: ReturnType<typeof setInterval> | null = null;

async function apply(): Promise<void> {
  const on = useUi.getState().shareConnection && useAuth.getState().status === "authed";
  if (isNative) {
    const token = authToken();
    if (on && token) await Relay.start({ url: relayUrl(), token });
    else await Relay.stop();
    return;
  }
  const host = desktopHost();
  if (!host) return;
  if (refresh) clearInterval(refresh);
  refresh = null;
  if (!on) {
    host.postMessage(JSON.stringify({ relay: null }));
    return;
  }
  // The page signs in with a cookie the host can't read: hand it a token (12 h), renewed often.
  const send = async () => {
    const { token } = await api.auth.mediaToken();
    host.postMessage(JSON.stringify({ relay: { url: relayUrl(), token } }));
  };
  await send();
  refresh = setInterval(() => void send().catch(() => {}), 4 * 3600_000);
}

/** Keep the app's connection sharing in step with the setting and sign-in. */
export function startConnectionSharing(): void {
  if (!canShareConnection()) return;
  const run = () => void apply().catch(() => {});
  run();
  useUi.subscribe((s, prev) => s.shareConnection !== prev.shareConnection && run());
  useAuth.subscribe((s, prev) => s.status !== prev.status && run());
}
