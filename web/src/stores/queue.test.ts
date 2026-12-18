import { describe, expect, it } from "vitest";
import type { QueueEntry } from "@/api/types";
import { seededRng } from "@/lib/utils";
import {
  addBeforeAuto,
  addToEnd,
  advance,
  back,
  clearUpcoming,
  current,
  cycleRepeat,
  emptyQueue,
  move,
  normalizeRepeat,
  peekNext,
  playNext,
  remaining,
  removeAt,
  setQueue,
  toggleShuffle,
  type QueueState,
} from "./queue";

const e = (id: string): QueueEntry => ({ uid: `u-${id}`, track_id: id, priority: false });
const ids = (q: QueueState) => q.items.map((x) => x.track_id);
const list = (...xs: string[]) => xs.map(e);

describe("queue basics", () => {
  it("starts at the requested index", () => {
    const q = setQueue(emptyQueue, list("a", "b", "c"), 1);
    expect(current(q)?.track_id).toBe("b");
  });

  it("advances, stops at the end with repeat off", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 0);
    let r = advance(q);
    expect(current(r.state)?.track_id).toBe("b");
    q = r.state;
    r = advance(q);
    expect(r.ended).toBe(true);
  });

  it("starts endless and cycles endless → off → all → endless", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 1);
    expect(q.repeat).toBe("endless");
    q = cycleRepeat(q);
    expect(q.repeat).toBe("off");
    q = cycleRepeat(q);
    expect(q.repeat).toBe("all");
    q = cycleRepeat(q);
    expect(q.repeat).toBe("endless");
  });

  it("wraps with repeat all; a single entry restarts", () => {
    let q = setQueue({ ...emptyQueue, repeat: "all" }, list("a", "b"), 1);
    const r = advance(q);
    expect(r.ended).toBe(false);
    expect(current(r.state)?.track_id).toBe("a");
    q = setQueue({ ...emptyQueue, repeat: "all" }, list("a"), 0);
    expect(advance(q).restart).toBe(true);
  });

  it("endless does not wrap: the end is reached until more is appended", () => {
    let q = setQueue({ ...emptyQueue, repeat: "endless" }, list("a", "b"), 1);
    expect(remaining(q)).toBe(0);
    expect(advance(q).ended).toBe(true);
    expect(current(back({ ...q, index: 0 }))?.track_id).toBe("a");
    q = addToEnd(q, list("c"));
    expect(remaining(q)).toBe(1);
    expect(current(advance(q).state)?.track_id).toBe("c");
  });

  it("reads the retired repeat-one mode as repeat all", () => {
    expect(normalizeRepeat("one")).toBe("all");
    expect(normalizeRepeat("endless")).toBe("endless");
    expect(normalizeRepeat("bogus")).toBe("off");
    expect(normalizeRepeat(undefined)).toBe("off");
  });

  it("goes back and wraps backwards only with repeat all", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 0);
    expect(current(back(q))?.track_id).toBe("a");
    q = { ...q, repeat: "all" };
    expect(current(back(q))?.track_id).toBe("b");
  });
});

describe("play next", () => {
  it("inserts after current, and later play-next items after earlier ones", () => {
    let q = setQueue(emptyQueue, list("a", "b", "c"), 0);
    q = playNext(q, [e("x")]);
    q = playNext(q, [e("y")]);
    expect(ids(q)).toEqual(["a", "x", "y", "b", "c"]);
  });

  it("add to end appends", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 0);
    q = addToEnd(q, [e("z")]);
    q = playNext(q, [e("x")]);
    expect(ids(q)).toEqual(["a", "x", "b", "z"]);
  });

  it("priority clears once the entry plays", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 0);
    q = playNext(q, [e("x")]);
    q = advance(q).state;
    expect(current(q)?.priority).toBe(false);
    q = playNext(q, [e("y")]);
    expect(ids(q)).toEqual(["a", "x", "y", "b"]);
  });

  it("on an empty queue becomes the queue", () => {
    const q = playNext(emptyQueue, [e("x")]);
    expect(current(q)?.track_id).toBe("x");
  });
});

describe("shuffle", () => {
  it("keeps current and play-next entries in place, restores order when turned off", () => {
    let q = setQueue(emptyQueue, list("a", "b", "c", "d", "e", "f"), 1);
    q = playNext(q, [e("x")]);
    q = toggleShuffle(q, seededRng(7));
    expect(q.shuffle).toBe(true);
    expect(ids(q).slice(0, 3)).toEqual(["a", "b", "x"]);
    expect([...ids(q)].sort()).toEqual(["a", "b", "c", "d", "e", "f", "x"]);
    q = advance(q).state; // now on x
    q = toggleShuffle(q);
    expect(q.shuffle).toBe(false);
    expect(ids(q)).toEqual(["a", "b", "x", "c", "d", "e", "f"]);
    expect(current(q)?.track_id).toBe("x");
  });

  it("setQueue with shuffle on plays the chosen track first", () => {
    const q0 = { ...emptyQueue, shuffle: true };
    const q = setQueue(q0, list("a", "b", "c", "d"), 2, seededRng(3));
    expect(current(q)?.track_id).toBe("c");
    expect(q.index).toBe(0);
    expect(q.original).toEqual(["u-a", "u-b", "u-c", "u-d"]);
  });

  it("entries added while shuffled survive unshuffle", () => {
    let q = setQueue({ ...emptyQueue, shuffle: true }, list("a", "b", "c"), 0, seededRng(1));
    q = addToEnd(q, [e("z")]);
    q = toggleShuffle(q);
    expect(ids(q)).toEqual(["a", "b", "c", "z"]);
  });
});

describe("editing", () => {
  it("removing before current keeps the current entry", () => {
    let q = setQueue(emptyQueue, list("a", "b", "c"), 2);
    q = removeAt(q, 0);
    expect(current(q)?.track_id).toBe("c");
  });

  it("removing the current entry moves to the following one", () => {
    let q = setQueue(emptyQueue, list("a", "b", "c"), 1);
    q = removeAt(q, 1);
    expect(current(q)?.track_id).toBe("c");
    q = removeAt(q, 1);
    expect(current(q)?.track_id).toBe("a");
    q = removeAt(q, 0);
    expect(q.index).toBe(-1);
  });

  it("moving keeps the current entry current", () => {
    let q = setQueue(emptyQueue, list("a", "b", "c", "d"), 1);
    q = move(q, 3, 0);
    expect(ids(q)).toEqual(["d", "a", "b", "c"]);
    expect(current(q)?.track_id).toBe("b");
  });

  it("clear upcoming keeps history and current", () => {
    let q = setQueue(emptyQueue, list("a", "b", "c"), 1);
    q = clearUpcoming(q);
    expect(ids(q)).toEqual(["a", "b"]);
    expect(peekNext(q)).toBeNull();
  });

  it("peekNext honours repeat", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 1);
    expect(peekNext(q)).toBeNull();
    q = { ...q, repeat: "all" };
    expect(peekNext(q)?.track_id).toBe("a");
    q = { ...q, repeat: "endless" };
    expect(peekNext(q)).toBeNull();
  });
});

describe("add to queue with endless entries coming up", () => {
  it("goes after what was queued by hand, before endless", () => {
    let q = setQueue(emptyQueue, list("a", "b"), 0);
    q = addToEnd(q, list("x", "y")); // endless top-up
    const auto = new Set(["u-x", "u-y"]);
    q = addBeforeAuto(q, list("c"), (u) => auto.has(u));
    expect(ids(q)).toEqual(["a", "b", "c", "x", "y"]);
  });

  it("appends when nothing upcoming came from endless", () => {
    const q = addBeforeAuto(setQueue(emptyQueue, list("a", "b"), 0), list("c"), () => false);
    expect(ids(q)).toEqual(["a", "b", "c"]);
  });

  it("ignores endless entries already played", () => {
    let q = setQueue(emptyQueue, list("a", "x", "b"), 2);
    q = addBeforeAuto(q, list("c"), (u) => u === "u-x");
    expect(ids(q)).toEqual(["a", "x", "b", "c"]);
  });
});
