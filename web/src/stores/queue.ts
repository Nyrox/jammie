// Pure play-queue logic. The player store wraps these functions; they are unit tested.
import type { QueueEntry, RepeatMode } from "@/api/types";
import { shuffled } from "@/lib/utils";

export interface QueueState {
  /** Entries in play order (shuffle already applied). */
  items: QueueEntry[];
  /** Index of the current entry, -1 when empty. */
  index: number;
  shuffle: boolean;
  /** uid order before shuffling (restored when shuffle is turned off). */
  original: string[] | null;
  repeat: RepeatMode;
}

export const emptyQueue: QueueState = { items: [], index: -1, shuffle: false, original: null, repeat: "endless" };

export function current(q: QueueState): QueueEntry | null {
  return q.index >= 0 && q.index < q.items.length ? q.items[q.index] : null;
}

export function upcoming(q: QueueState): QueueEntry[] {
  return q.items.slice(q.index + 1);
}

/** Replace the queue and start at `start`. With shuffle on, the start entry plays first. */
export function setQueue(q: QueueState, entries: QueueEntry[], start = 0, rng: () => number = Math.random): QueueState {
  const items = entries.map((e) => ({ ...e, priority: false }));
  if (items.length === 0) return { ...q, items: [], index: -1, original: null };
  const s = Math.max(0, Math.min(start, items.length - 1));
  if (!q.shuffle) return { ...q, items, index: s, original: null };
  const first = items[s];
  const rest = items.filter((_, i) => i !== s);
  return {
    ...q,
    items: [first, ...shuffled(rest, rng)],
    index: 0,
    original: items.map((e) => e.uid),
  };
}

/** Position right after the current entry and any "play next" entries already queued. */
function nextSlot(q: QueueState): number {
  let pos = q.index + 1;
  while (pos < q.items.length && q.items[pos].priority) pos++;
  return pos;
}

/** Insert entries to play after the current one (after earlier "play next" entries). */
export function playNext(q: QueueState, entries: QueueEntry[]): QueueState {
  if (entries.length === 0) return q;
  const marked = entries.map((e) => ({ ...e, priority: true }));
  if (q.items.length === 0) {
    return { ...q, items: marked, index: 0, original: q.shuffle ? marked.map((e) => e.uid) : null };
  }
  const pos = nextSlot(q);
  const items = [...q.items.slice(0, pos), ...marked, ...q.items.slice(pos)];
  let original = q.original;
  if (original) {
    // Keep the logical order consistent: after current (and its priority followers).
    const cur = current(q);
    let opos = cur ? original.indexOf(cur.uid) + 1 : 0;
    const prioritySet = new Set(q.items.filter((e) => e.priority).map((e) => e.uid));
    while (opos < original.length && prioritySet.has(original[opos])) opos++;
    original = [...original.slice(0, opos), ...marked.map((e) => e.uid), ...original.slice(opos)];
  }
  return { ...q, items, original };
}

/** Append entries to the end of the queue. */
export function addToEnd(q: QueueState, entries: QueueEntry[]): QueueState {
  if (entries.length === 0) return q;
  const clean = entries.map((e) => ({ ...e, priority: false }));
  const items = [...q.items, ...clean];
  return {
    ...q,
    items,
    index: q.index < 0 ? 0 : q.index,
    original: q.original ? [...q.original, ...clean.map((e) => e.uid)] : null,
  };
}

/**
 * "Add to queue" with endless entries coming up: after what was queued by hand, before the first
 * upcoming endless entry (endless fills the queue once it runs out, so it goes last).
 */
export function addBeforeAuto(q: QueueState, entries: QueueEntry[], isAuto: (uid: string) => boolean): QueueState {
  if (entries.length === 0) return q;
  let pos = -1;
  for (let i = Math.max(q.index + 1, 0); i < q.items.length; i++) {
    if (isAuto(q.items[i].uid)) {
      pos = i;
      break;
    }
  }
  if (pos < 0) return addToEnd(q, entries);
  const clean = entries.map((e) => ({ ...e, priority: false }));
  const items = [...q.items.slice(0, pos), ...clean, ...q.items.slice(pos)];
  let original = q.original;
  if (original) {
    const at = original.indexOf(q.items[pos].uid);
    original = at < 0 ? [...original, ...clean.map((e) => e.uid)] : [...original.slice(0, at), ...clean.map((e) => e.uid), ...original.slice(at)];
  }
  return { ...q, items, original };
}

export function removeAt(q: QueueState, idx: number): QueueState {
  if (idx < 0 || idx >= q.items.length) return q;
  const removed = q.items[idx];
  const items = q.items.filter((_, i) => i !== idx);
  let index = q.index;
  if (idx < q.index) index--;
  else if (idx === q.index) index = Math.min(index, items.length - 1);
  if (items.length === 0) index = -1;
  return { ...q, items, index, original: q.original ? q.original.filter((u) => u !== removed.uid) : null };
}

export function removeUids(q: QueueState, uids: Set<string>): QueueState {
  let s = q;
  for (let i = s.items.length - 1; i >= 0; i--) {
    if (uids.has(s.items[i].uid)) s = removeAt(s, i);
  }
  return s;
}

/** Move an entry; the current entry stays current. */
export function move(q: QueueState, from: number, to: number): QueueState {
  if (from === to || from < 0 || to < 0 || from >= q.items.length || to >= q.items.length) return q;
  const cur = current(q);
  const items = q.items.slice();
  const [moved] = items.splice(from, 1);
  items.splice(to, 0, moved);
  const index = cur ? items.findIndex((e) => e.uid === cur.uid) : q.index;
  return { ...q, items, index };
}

export function jump(q: QueueState, idx: number): QueueState {
  if (idx < 0 || idx >= q.items.length) return q;
  return { ...q, index: idx, items: clearPriority(q.items, idx) };
}

function clearPriority(items: QueueEntry[], idx: number): QueueEntry[] {
  if (!items[idx]?.priority) return items;
  const copy = items.slice();
  copy[idx] = { ...copy[idx], priority: false };
  return copy;
}

export interface AdvanceResult {
  state: QueueState;
  /** Reached the end (repeat off, or endless before it topped the queue up) — playback should stop. */
  ended: boolean;
  /** Same entry again (repeat all with a single entry) — restart it. */
  restart: boolean;
}

/** Go to the next entry. `auto` = the current track finished by itself. */
export function advance(q: QueueState, rng: () => number = Math.random): AdvanceResult {
  if (q.items.length === 0) return { state: q, ended: true, restart: false };
  const next = q.index + 1;
  if (next < q.items.length) {
    return { state: { ...q, index: next, items: clearPriority(q.items, next) }, ended: false, restart: false };
  }
  if (q.repeat === "all") {
    if (q.shuffle && q.items.length > 2) {
      // New random order for the next round; avoid repeating the last track immediately.
      const last = q.items[q.items.length - 1];
      let order = shuffled(q.items, rng);
      if (order[0].uid === last.uid) order = [...order.slice(1), order[0]];
      return { state: { ...q, items: order, index: 0 }, ended: false, restart: false };
    }
    return { state: { ...q, index: 0 }, ended: false, restart: q.items.length === 1 };
  }
  return { state: q, ended: true, restart: false };
}

/** Go to the previous entry (wraps with repeat all). */
export function back(q: QueueState): QueueState {
  if (q.items.length === 0) return q;
  if (q.index > 0) return { ...q, index: q.index - 1 };
  if (q.repeat === "all") return { ...q, index: q.items.length - 1 };
  return { ...q, index: 0 };
}

/** Toggle shuffle. Played entries and queued "play next" entries keep their position. */
export function toggleShuffle(q: QueueState, rng: () => number = Math.random): QueueState {
  if (!q.shuffle) {
    const head = q.items.slice(0, q.index + 1);
    const rest = q.items.slice(q.index + 1);
    let p = 0;
    while (p < rest.length && rest[p].priority) p++;
    return {
      ...q,
      shuffle: true,
      original: q.items.map((e) => e.uid),
      items: [...head, ...rest.slice(0, p), ...shuffled(rest.slice(p), rng)],
    };
  }
  const cur = current(q);
  let items = q.items;
  if (q.original) {
    const pos = new Map(q.original.map((u, i) => [u, i]));
    const known = q.items.filter((e) => pos.has(e.uid)).sort((a, b) => pos.get(a.uid)! - pos.get(b.uid)!);
    const unknown = q.items.filter((e) => !pos.has(e.uid));
    items = [...known, ...unknown];
  }
  return {
    ...q,
    shuffle: false,
    original: null,
    items,
    index: cur ? items.findIndex((e) => e.uid === cur.uid) : q.index,
  };
}

/** off → all → endless → off. */
export function cycleRepeat(q: QueueState): QueueState {
  const next: RepeatMode = q.repeat === "off" ? "all" : q.repeat === "all" ? "endless" : "off";
  return { ...q, repeat: next };
}

/** Repeat modes from older clients/storage ("one" was retired; it reads as "all"). */
export function normalizeRepeat(r: string | null | undefined): RepeatMode {
  return r === "all" || r === "one" ? "all" : r === "endless" ? "endless" : "off";
}

/** Entries after the current one. */
export function remaining(q: QueueState): number {
  return q.index < 0 ? 0 : q.items.length - q.index - 1;
}

/** Drop everything after the current entry. */
export function clearUpcoming(q: QueueState): QueueState {
  const keep = q.items.slice(0, q.index + 1);
  const keepSet = new Set(keep.map((e) => e.uid));
  return { ...q, items: keep, original: q.original ? q.original.filter((u) => keepSet.has(u)) : null };
}

export function clearAll(q: QueueState): QueueState {
  return { ...q, items: [], index: -1, original: null };
}

/** The entry that will play after the current one (for preloading), honouring repeat. */
export function peekNext(q: QueueState): QueueEntry | null {
  if (q.items.length === 0) return null;
  if (q.index + 1 < q.items.length) return q.items[q.index + 1];
  if (q.repeat === "all" && !q.shuffle) return q.items[0];
  return null;
}
