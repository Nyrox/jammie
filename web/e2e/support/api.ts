// Minimal Node-side API client (bearer token) for seeding and for asserting server state.
import fs from "node:fs";
import path from "node:path";
import { OWNER } from "./env";

export interface JobLite {
  id: string;
  kind: string;
  status: "queued" | "running" | "done" | "failed" | "cancelled";
  title: string;
  error: string | null;
  result: unknown;
  parent_id: string | null;
}

export class Api {
  constructor(
    readonly baseURL: string,
    readonly token: string,
  ) {}

  static async login(baseURL: string, deviceName = "e2e api", creds = OWNER): Promise<Api> {
    const r = await fetch(`${baseURL}/api/v1/auth/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ username: creds.username, password: creds.password, device_name: deviceName, platform: "cli" }),
    });
    if (!r.ok) throw new Error(`login failed: ${r.status} ${await r.text()}`);
    const body = (await r.json()) as { token: string };
    return new Api(baseURL, body.token);
  }

  async req<T>(method: string, p: string, body?: unknown, query?: Record<string, string | number | boolean | undefined>): Promise<T> {
    const qs = query
      ? "?" +
        new URLSearchParams(
          Object.entries(query)
            .filter(([, v]) => v !== undefined)
            .map(([k, v]) => [k, String(v)]),
        ).toString()
      : "";
    const r = await fetch(`${this.baseURL}/api/v1${p}${qs}`, {
      method,
      headers: { Authorization: `Bearer ${this.token}`, ...(body !== undefined ? { "Content-Type": "application/json" } : {}) },
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    if (!r.ok) throw new Error(`${method} ${p} → ${r.status} ${await r.text()}`);
    if (r.status === 204) return undefined as T;
    const ct = r.headers.get("content-type") ?? "";
    return (ct.includes("json") ? await r.json() : await r.text()) as T;
  }

  get<T>(p: string, query?: Record<string, string | number | boolean | undefined>) {
    return this.req<T>("GET", p, undefined, query);
  }
  post<T>(p: string, body?: unknown) {
    return this.req<T>("POST", p, body ?? {});
  }
  put<T>(p: string, body?: unknown) {
    return this.req<T>("PUT", p, body ?? {});
  }
  patch<T>(p: string, body?: unknown) {
    return this.req<T>("PATCH", p, body ?? {});
  }
  del<T>(p: string) {
    return this.req<T>("DELETE", p);
  }

  async albumId(title: string): Promise<string> {
    const page = await this.get<{ items: { id: string; title: string }[] }>("/albums", { limit: 200 });
    const a = page.items.find((x) => x.title === title);
    if (!a) throw new Error(`album ${title} not in library: ${page.items.map((x) => x.title).join(", ")}`);
    return a.id;
  }

  async artistId(name: string): Promise<string> {
    const page = await this.get<{ items: { id: string; name: string }[] }>("/artists", { limit: 200 });
    const a = page.items.find((x) => x.name === name);
    if (!a) throw new Error(`artist ${name} not in library: ${page.items.map((x) => x.name).join(", ")}`);
    return a.id;
  }

  async trackId(title: string): Promise<string> {
    const page = await this.get<{ items: { id: string; title: string }[] }>("/tracks", { limit: 500 });
    const t = page.items.find((x) => x.title === title);
    if (!t) throw new Error(`track ${title} not in library`);
    return t.id;
  }

  /** Make the server deterministic offline: no automatic MusicBrainz identification. */
  async quietSettings(): Promise<void> {
    const s = await this.get<{ library: Record<string, unknown> }>("/settings");
    await this.patch("/settings", {
      library: { ...s.library, online_metadata: false, auto_identify: false, fetch_artist_images: false, discography_find_sources: false, discography_refresh_days: 3650 },
    });
  }

  /** Upload files (multipart `files[]`, filename = relative path) and return the import job id. */
  async upload(files: { abs: string; rel: string }[]): Promise<string> {
    const form = new FormData();
    for (const f of files) form.append("files[]", new Blob([fs.readFileSync(f.abs)]), f.rel);
    const r = await fetch(`${this.baseURL}/api/v1/imports/upload`, {
      method: "POST",
      headers: { Authorization: `Bearer ${this.token}` },
      body: form,
    });
    if (!r.ok) throw new Error(`upload failed: ${r.status} ${await r.text()}`);
    return ((await r.json()) as { job_id: string }).job_id;
  }

  async job(id: string): Promise<JobLite> {
    return this.get<JobLite>(`/jobs/${encodeURIComponent(id)}`);
  }

  /** Wait for a job (and its children) to finish; throws when it failed. */
  async waitJob(id: string, timeoutMs = 120_000): Promise<JobLite> {
    const deadline = Date.now() + timeoutMs;
    for (;;) {
      const j = await this.job(id);
      if (j.status === "done") return j;
      if (j.status === "failed" || j.status === "cancelled") throw new Error(`job ${j.title} ${j.status}: ${j.error}`);
      if (Date.now() > deadline) throw new Error(`job ${j.title} still ${j.status} after ${timeoutMs} ms`);
      await new Promise((r) => setTimeout(r, 300));
    }
  }

  /** Wait until no import job is queued or running. */
  async waitImportsIdle(timeoutMs = 120_000): Promise<void> {
    const deadline = Date.now() + timeoutMs;
    for (;;) {
      const page = await this.get<{ items: JobLite[] }>("/jobs", { status: "queued,running", roots: false, limit: 200 });
      const busy = page.items.filter((j) => j.kind.startsWith("import") || j.kind.startsWith("ingest"));
      if (!busy.length) return;
      if (Date.now() > deadline) throw new Error(`imports still busy: ${busy.map((j) => j.title).join(", ")}`);
      await new Promise((r) => setTimeout(r, 300));
    }
  }
}

export function filesUnder(dir: string, base = dir): { abs: string; rel: string }[] {
  return fs
    .readdirSync(dir, { withFileTypes: true })
    .sort((a, b) => a.name.localeCompare(b.name))
    .flatMap((e) => {
      const abs = path.join(dir, e.name);
      return e.isDirectory() ? filesUnder(abs, base) : [{ abs, rel: path.relative(base, abs).split(path.sep).join("/") }];
    });
}
