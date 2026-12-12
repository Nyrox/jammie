// Tracks actual listening time per queue entry and reports plays through the sync outbox.
import type { PlayContext, PlayReport, QueueEntry, RemoteTrack, TrackSummary } from "@/api/types";
import { ulid } from "@/lib/ids";
import { reportPlay } from "@/offline/actions";

interface Listen {
  id: string;
  uid: string;
  trackId: string | null;
  remote: RemoteTrack | null;
  startedAt: number;
  msPlayed: number;
  durationMs: number | null;
  lastPos: number | null;
  context: PlayContext | null;
  endedNaturally: boolean;
}

const KEY = "jammie-listen";
const MIN_REPORT_MS = 1500;

/** Scrobble rule from the API docs: ≥ 50 % or ≥ 4 min counts as a play. */
export function isCompleted(msPlayed: number, durationMs: number | null): boolean {
  if (msPlayed >= 240_000) return true;
  return !!durationMs && msPlayed >= durationMs * 0.5;
}

/** Skipped early: < 30 s and < 50 %, and not ended by itself. */
export function isSkipped(msPlayed: number, durationMs: number | null, endedNaturally: boolean): boolean {
  if (endedNaturally) return false;
  if (isCompleted(msPlayed, durationMs)) return false;
  return msPlayed < 30_000;
}

export function toReport(l: Listen): PlayReport | null {
  const completed = l.endedNaturally || isCompleted(l.msPlayed, l.durationMs);
  if (l.msPlayed < MIN_REPORT_MS && !completed) return null;
  return {
    id: l.id,
    ...(l.trackId ? { track_id: l.trackId } : l.remote ? { remote: l.remote } : {}),
    started_at: l.startedAt,
    ms_played: Math.round(l.msPlayed),
    ...(l.durationMs ? { duration_ms: Math.round(l.durationMs) } : {}),
    completed,
    skipped: isSkipped(l.msPlayed, l.durationMs, l.endedNaturally),
    ...(l.context ? { context: l.context } : {}),
  };
}

export class PlayReporter {
  private cur: Listen | null = null;
  private lastPersist = 0;

  /** A different entry became current (or the same entry restarted). Finalises the previous one. */
  switchTo(entry: QueueEntry | null, track: TrackSummary | null, context: PlayContext | null = null): void {
    this.finalize();
    if (!entry) return;
    this.cur = {
      id: ulid(),
      uid: entry.uid,
      trackId: entry.track_id ?? null,
      remote: entry.remote ?? null,
      startedAt: Date.now(),
      msPlayed: 0,
      durationMs: track?.duration_ms ?? entry.remote?.duration_ms ?? null,
      lastPos: null,
      context,
      endedNaturally: false,
    };
  }

  setDuration(ms: number): void {
    if (this.cur && Number.isFinite(ms) && ms > 0) this.cur.durationMs = ms;
  }

  /** Position update from the engine. Only small forward steps count as listening. */
  tick(posMs: number): void {
    const c = this.cur;
    if (!c) return;
    if (c.lastPos !== null) {
      const delta = posMs - c.lastPos;
      if (delta > 0 && delta < 2500) c.msPlayed += delta;
    }
    c.lastPos = posMs;
    if (Date.now() - this.lastPersist > 5000) this.persist();
  }

  seeked(posMs: number): void {
    if (this.cur) this.cur.lastPos = posMs;
  }

  ended(): void {
    if (this.cur) {
      this.cur.endedNaturally = true;
      this.finalize();
    }
  }

  finalize(): void {
    const c = this.cur;
    this.cur = null;
    try {
      localStorage.removeItem(KEY);
    } catch {
      /* ignore */
    }
    if (!c) return;
    const r = toReport(c);
    if (r) void reportPlay(r);
  }

  /** Save the in-progress listen so a closed tab still reports it next time. */
  persist(): void {
    this.lastPersist = Date.now();
    try {
      if (this.cur) localStorage.setItem(KEY, JSON.stringify(this.cur));
    } catch {
      /* ignore */
    }
  }

  /** Report a listen left over from a previous session. */
  recover(): void {
    try {
      const raw = localStorage.getItem(KEY);
      localStorage.removeItem(KEY);
      if (!raw) return;
      const l = JSON.parse(raw) as Listen;
      const r = toReport(l);
      if (r) void reportPlay(r);
    } catch {
      /* ignore */
    }
  }
}
