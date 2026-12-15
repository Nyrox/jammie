// Running inside the Android app (Capacitor): the page is local, the Jammie server is
// elsewhere. Requests go to the server address the user entered, authenticated with the
// device token (no cookies across origins).

const SERVER_KEY = "jammie.server";
const TOKEN_KEY = "jammie.token";

interface CapacitorGlobal {
  isNativePlatform?: () => boolean;
  getPlatform?: () => string;
}

export const isNative: boolean = !!(globalThis as { Capacitor?: CapacitorGlobal }).Capacitor?.isNativePlatform?.();

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, v: string | null): void {
  try {
    if (v === null) localStorage.removeItem(key);
    else localStorage.setItem(key, v);
  } catch {
    /* storage unavailable */
  }
}

/** `http://192.168.1.20:8484` → origin without a trailing slash. Accepts a bare host:port. */
export function normalizeServer(input: string): string {
  let s = input.trim();
  if (!s) return "";
  if (!/^https?:\/\//i.test(s)) s = /^[\d.]+(:\d+)?$|^localhost\b|:\d+$/.test(s) ? `http://${s}` : `https://${s}`;
  try {
    const u = new URL(s);
    return `${u.protocol}//${u.host}`;
  } catch {
    return "";
  }
}

/** The server's origin ("" on the web, where the page comes from the server itself). */
export function serverOrigin(): string {
  return isNative ? (read(SERVER_KEY) ?? "") : "";
}

/** Change the server (the app reloads to use it). */
export function setServerOrigin(origin: string): void {
  write(SERVER_KEY, origin || null);
}

export function authToken(): string | null {
  return isNative ? read(TOKEN_KEY) : null;
}

export function setAuthToken(token: string | null): void {
  write(TOKEN_KEY, token);
}

/** Add the token to a media/websocket URL (those can't carry headers). */
export function withToken(url: string): string {
  const t = authToken();
  if (!t) return url;
  return `${url}${url.includes("?") ? "&" : "?"}token=${encodeURIComponent(t)}`;
}
