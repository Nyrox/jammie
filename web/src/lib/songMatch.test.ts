import { describe, expect, it } from "vitest";
import type { QueueEntry, RemoteTrack, TrackMatch, TrackSummary } from "@/api/types";
import { toMatch } from "./songMatch";
import { remoteKey, useMatches, withMatches } from "@/stores/matches";

const remote = (id: string, extra: Partial<RemoteTrack> = {}): RemoteTrack => ({
  provider: "youtube",
  id,
  url: `https://music.youtube.com/watch?v=${id}`,
  title: `Song ${id}`,
  artist: "Uploader",
  artists: ["Uploader"],
  album: null,
  album_id: null,
  duration_ms: 200_000,
  artwork_url: null,
  isrc: null,
  track_number: null,
  disc_number: null,
  year: null,
  streamable: true,
  library_track_id: null,
  ...extra,
});
const entry = (r: RemoteTrack | null, uid = r?.id ?? "lib"): QueueEntry => (r ? { uid, remote: r, priority: false } : { uid, track_id: "t1", priority: false });
const match = (t: RemoteTrack, library: Partial<TrackSummary> | null = null): TrackMatch => ({ track: t, library: library as TrackSummary | null, preferred: null });

describe("toMatch", () => {
  const items = [entry(remote("a")), entry(null), entry(remote("b")), entry(remote("c")), entry(remote("b"), "b2"), entry(remote("d"))];

  it("goes from the current song onwards, then back through what played", () => {
    expect(toMatch(items, 2, () => false).map((t) => t.id)).toEqual(["b", "c", "d", "a"]);
  });

  it("skips songs already matched and stops at the batch size", () => {
    expect(toMatch(items, 0, (k) => k === "youtube:b", 2).map((t) => t.id)).toEqual(["a", "c"]);
  });

  it("starts at the top of a queue that hasn't started", () => {
    expect(toMatch(items, -1, () => false, 1).map((t) => t.id)).toEqual(["a"]);
  });
});

describe("withMatches", () => {
  it("describes matched songs better without changing what plays", () => {
    const video = remote("a", { title: "Band - Song (Official Video)", url: "https://youtu.be/a" });
    const items = [entry(video), entry(null), entry(remote("z"))];
    const better = { ...video, url: "elsewhere", title: "Song", artist: "Band", artists: ["Band"], album: "Record", library_track_id: "t9" };
    const out = withMatches(items, [match(better)]);
    expect(out[0]).toMatchObject({ uid: "a", remote: { title: "Song", album: "Record", library_track_id: "t9", url: "https://youtu.be/a" } });
    expect(out[1]).toBe(items[1]);
    expect(out[2]).toBe(items[2]);
  });

  it("keeps the same array when nothing changes", () => {
    const items = [entry(remote("a"))];
    expect(withMatches(items, [match(remote("a"))])).toBe(items);
    expect(withMatches(items, [])).toBe(items);
  });
});

describe("match store", () => {
  it("marks only songs the library didn't have for another look", () => {
    useMatches.getState().put([match(remote("own"), { id: "t1" }), match(remote("not"))]);
    useMatches.getState().markStale();
    expect(Object.keys(useMatches.getState().stale)).toEqual([remoteKey(remote("not"))]);
    useMatches.getState().put([match(remote("not"))]);
    expect(useMatches.getState().stale).toEqual({});
  });
});
