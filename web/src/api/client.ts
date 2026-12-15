import type { ApiError } from "./types";
import { authToken, isNative, serverOrigin } from "@/lib/native";

/** In the Android app, the server's full address; on the web, the page's own origin. */
export const API_BASE = `${serverOrigin()}/api/v1`;

/** Error thrown for non-2xx API responses (and network failures, with status 0). */
export class ApiRequestError extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
    this.name = "ApiRequestError";
  }
  get isNetwork(): boolean {
    return this.status === 0;
  }
}

type UnauthorizedHandler = () => void;
let onUnauthorized: UnauthorizedHandler | null = null;

/** Register the handler invoked on 401 responses (the auth store redirects to login). */
type ReachabilityHandler = (reachable: boolean) => void;
let onReachability: ReachabilityHandler | null = null;

/** Notified on every request outcome: false on network failure / gateway errors, true otherwise. */
export function setReachabilityHandler(fn: ReachabilityHandler | null): void {
  onReachability = fn;
}

export function setUnauthorizedHandler(fn: UnauthorizedHandler | null): void {
  onUnauthorized = fn;
}

export type Query = Record<string, string | number | boolean | null | undefined>;

/** Build `?a=1&b=2` from an object, dropping null/undefined/empty values. */
export function toQueryString(q?: Query | object | null): string {
  if (!q) return "";
  const params = new URLSearchParams();
  for (const [k, v] of Object.entries(q as Record<string, unknown>)) {
    if (v === undefined || v === null || v === "") continue;
    if (Array.isArray(v)) {
      if (v.length) params.set(k, v.join(","));
      continue;
    }
    params.set(k, String(v));
  }
  const s = params.toString();
  return s ? `?${s}` : "";
}

export interface RequestOptions {
  query?: Query | object | null;
  body?: unknown;
  /** Raw body (Blob/FormData) — sent as-is. */
  raw?: BodyInit;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  /** Don't trigger the global 401 handler (login form, server info). */
  noAuthRedirect?: boolean;
}

export async function request<T>(method: string, path: string, opts: RequestOptions = {}): Promise<T> {
  const headers: Record<string, string> = { Accept: "application/json", ...opts.headers };
  const token = authToken();
  if (token) headers.Authorization = `Bearer ${token}`;
  let body: BodyInit | undefined;
  if (opts.raw !== undefined) {
    body = opts.raw;
  } else if (opts.body !== undefined) {
    headers["Content-Type"] = "application/json";
    body = JSON.stringify(opts.body);
  }
  let res: Response;
  try {
    res = await fetch(`${API_BASE}${path}${toQueryString(opts.query)}`, {
      method,
      headers,
      body,
      credentials: isNative ? "omit" : "include",
      signal: opts.signal,
    });
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") throw e;
    onReachability?.(false);
    throw new ApiRequestError(0, "network", "Cannot reach the server");
  }
  // A reverse proxy answering 502/503/504 means the server itself is down.
  const gatewayDown = res.status === 502 || res.status === 503 || res.status === 504;
  onReachability?.(!gatewayDown);
  if (gatewayDown) throw new ApiRequestError(0, "network", "The server is not responding");
  if (res.status === 401 && !opts.noAuthRedirect) {
    onUnauthorized?.();
  }
  if (!res.ok) {
    let code = "http";
    let message = `${res.status} ${res.statusText}`;
    try {
      const err = (await res.json()) as ApiError;
      if (err?.error) {
        code = err.error.code;
        message = err.error.message;
      }
    } catch {
      /* not JSON */
    }
    throw new ApiRequestError(res.status, code, message);
  }
  if (res.status === 204) return undefined as T;
  const ct = res.headers.get("content-type") ?? "";
  if (!ct.includes("json")) return undefined as T;
  return (await res.json()) as T;
}

export const http = {
  get: <T>(path: string, query?: RequestOptions["query"], opts?: RequestOptions) =>
    request<T>("GET", path, { ...opts, query }),
  post: <T>(path: string, body?: unknown, opts?: RequestOptions) => request<T>("POST", path, { ...opts, body }),
  put: <T>(path: string, body?: unknown, opts?: RequestOptions) => request<T>("PUT", path, { ...opts, body }),
  patch: <T>(path: string, body?: unknown, opts?: RequestOptions) => request<T>("PATCH", path, { ...opts, body }),
  del: <T>(path: string, query?: RequestOptions["query"], opts?: RequestOptions) =>
    request<T>("DELETE", path, { ...opts, query }),
};

export function errorMessage(e: unknown): string {
  if (e instanceof ApiRequestError) return e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

/** Network-level failure (offline / server unreachable) — safe to queue for later. */
export function isNetworkError(e: unknown): boolean {
  return e instanceof ApiRequestError && e.isNetwork;
}
