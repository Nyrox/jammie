import { describe, expect, it } from "vitest";
import type { RemoteAlbum, RemoteTrack, ResolvedAlbum } from "@/api/types";
import { albumOrder, alignTracks, firstStreamable, playableMatches } from "./albumSources";

const t = (p: Partial<RemoteTrack>): RemoteTrack => ({
  provider: "youtube",
  id: Math.random().toString(36),
  url: "",
  title: "",
  artist: "100 gecs",
  artists: ["100 gecs"],
  album: "1000 gecs",
  album_id: null,
  duration_ms: null,
  artwork_url: null,
  isrc: null,
  track_number: null,
  disc_number: null,
  year: null,
  streamable: true,
  library_track_id: null,
  ...p,
});

const album = (p: Partial<RemoteAlbum>): RemoteAlbum => ({
  provider: "youtube",
  id: "a",
  url: "",
  title: "1000 gecs",
  artist: "100 gecs",
  artist_id: null,
  year: 2019,
  release_date: null,
  album_type: null,
  track_count: null,
  artwork_url: null,
  tracks: [],
  library_album_id: null,
  ...p,
});

describe("alignTracks", () => {
  const yt = [
    t({ title: "745 sticky", track_number: 1, duration_ms: 125_000 }),
    t({ title: "money machine (Official Audio)", track_number: 2, duration_ms: 115_000 }),
    t({ title: "800db cloud", track_number: 3, duration_ms: 141_000 }),
    t({ title: "I Need Help Immediately", track_number: 4, duration_ms: 93_000 }),
  ];

  it("matches by normalised title, ignoring order and noise", () => {
    const got = alignTracks([{ title: "Money Machine" }, { title: "745 Sticky" }], yt);
    expect(got.map((x) => x?.title)).toEqual(["money machine (Official Audio)", "745 sticky"]);
  });

  it("rejects a title match whose duration is clearly different", () => {
    expect(alignTracks([{ title: "800db cloud", durationMs: 300_000 }], yt)).toEqual([null]);
  });

  it("falls back to the same position only when durations agree", () => {
    const got = alignTracks(
      [
        { title: "i need help immediately!!", track: 4, durationMs: 94_000 }, // title differs, same slot + duration
        { title: "something else", track: 3, durationMs: 60_000 }, // same slot, wrong duration
        { title: "unknown", track: 1 }, // no duration: never by position
      ],
      yt,
    );
    expect(got.map((x) => x?.title ?? null)).toEqual(["I Need Help Immediately", null, null]);
  });

  it("uses each track once", () => {
    const got = alignTracks([{ title: "745 sticky" }, { title: "745 sticky" }], yt);
    expect(got[0]?.title).toBe("745 sticky");
    expect(got[1]).toBeNull();
  });

  it("handles non-latin titles", () => {
    const kino = [t({ title: "Группа крови", artist: "Кино", artists: ["Кино"] })];
    expect(alignTracks([{ title: "ГРУППА КРОВИ" }], kino)[0]?.title).toBe("Группа крови");
  });
});

describe("playableMatches", () => {
  const r = (provider: RemoteAlbum["provider"], id: string, score: number): ResolvedAlbum => ({ album: album({ provider, id }), score, reasons: [] });

  it("keeps confident, playable matches, best first, without the album being viewed", () => {
    const got = playableMatches([r("youtube", "y", 0.9), r("spotify", "s", 0.99), r("bandcamp", "b", 0.9), r("soundcloud", "c", 0.5), r("youtube", "self", 1)], {
      provider: "youtube",
      id: "self",
    });
    expect(got.map((x) => x.album.id)).toEqual(["b", "y"]);
  });
});

describe("firstStreamable", () => {
  it("skips missing and non-streamable candidates", () => {
    const a = t({ id: "spotify", provider: "spotify", streamable: false });
    const b = t({ id: "yt" });
    expect(firstStreamable([null, a, undefined, b])?.id).toBe("yt");
    expect(firstStreamable([a])).toBeNull();
  });
});

describe("albumOrder", () => {
  const lib = (id: string, track: number | null, disc = 1) => ({ id, track_number: track, disc_number: disc }) as unknown as import("@/api/types").TrackSummary;
  const miss = (track: number, disc = 1) => ({ disc_number: disc, track_number: track, title: `m${track}`, duration_ms: null, mb_recording_id: null });

  it("interleaves streamable missing tracks by disc and track number", () => {
    const s3 = t({ id: "s3" });
    const order = albumOrder([lib("a", 1), lib("b", 2), lib("d", 1, 2)], [miss(3), miss(4)], [s3, null]);
    expect(order.map((o) => o.lib?.id ?? o.remote?.id)).toEqual(["a", "b", "s3", "d"]);
  });

  it("keeps library order for tracks without numbers", () => {
    const order = albumOrder([lib("x", null), lib("y", null)], [], []);
    expect(order.map((o) => o.lib?.id)).toEqual(["x", "y"]);
  });
});
