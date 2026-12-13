import { describe, expect, it } from "vitest";
import type { QueueEntry, RadioTrack, RemoteTrack, TrackSummary } from "@/api/types";
import { contextSeeds, freshTracks, knownFrom, recentSeeds, songKey } from "./endless";

const track = (id: string, title = id, artist = "A", group = id): TrackSummary =>
  ({ id, title, artist_credit: artist, artists: [{ id: artist, name: artist }], song_group: group }) as TrackSummary;
const remote = (id: string, title: string, artist = "A", library_track_id: string | null = null): RemoteTrack =>
  ({ provider: "youtube", id, title, artist, artists: [artist], streamable: true, library_track_id }) as unknown as RemoteTrack;
const lib = (t: TrackSummary): RadioTrack => ({ track: t, remote: null, score: 1, reasons: [] });
const rem = (r: RemoteTrack): RadioTrack => ({ track: null, remote: r, score: 1, reasons: [] });
const entry = (track_id: string): QueueEntry => ({ uid: `u-${track_id}`, track_id, priority: false });

describe("endless seeds", () => {
  it("reuses a radio's seeds and maps other contexts to a seed", () => {
    expect(contextSeeds({ kind: "radio", id: "artist:a1,track:t1" })).toEqual([
      { kind: "artist", id: "a1" },
      { kind: "track", id: "t1" },
    ]);
    expect(contextSeeds({ kind: "album", id: "al" })).toEqual([{ kind: "album", id: "al" }]);
    expect(contextSeeds({ kind: "search", id: null })).toEqual([]);
    expect(contextSeeds({ kind: "queue", id: "x" })).toEqual([]);
    expect(contextSeeds(null)).toEqual([]);
  });

  it("falls back to the latest distinct library tracks", () => {
    const items: QueueEntry[] = [
      entry("a"),
      entry("b"),
      { uid: "r", remote: remote("y1", "Song", "A", "c"), priority: false },
      { uid: "r2", remote: remote("y2", "Other"), priority: false },
      entry("b"),
    ];
    expect(recentSeeds(items, 2)).toEqual([
      { kind: "track", id: "b" },
      { kind: "track", id: "c" },
    ]);
  });
});

describe("songKey", () => {
  it("ignores version notes and accents but keeps distinct parts", () => {
    expect(songKey("Hoppípolla (Remastered 2011)", "Sigur Rós")).toBe(songKey("Hoppipolla", "Sigur Ros"));
    expect(songKey("Song - Live at Wembley", "X")).toBe(songKey("Song", "X"));
    expect(songKey("Song (feat. Y)", "X")).toBe(songKey("Song", "X"));
    expect(songKey("Song (Part 1)", "X")).not.toBe(songKey("Song (Part 2)", "X"));
    expect(songKey("Song", "X")).not.toBe(songKey("Song", "Z"));
  });
});

describe("freshTracks", () => {
  it("drops queued tracks, other versions, remote copies and batch duplicates", () => {
    const tracks = { a: track("a", "Alpha"), b: track("b", "Beta", "A", "g-b") };
    const items: QueueEntry[] = [entry("a"), entry("b"), { uid: "r", remote: remote("y1", "Gamma"), priority: false }];
    const known = knownFrom(items, tracks);
    const out = freshTracks(
      [
        lib(track("a", "Alpha")), // queued
        lib(track("b2", "Beta (Live)", "A", "g-b")), // other version (song group)
        lib(track("a2", "Alpha - Remastered")), // same song, different group
        rem(remote("y1", "Gamma")), // queued remote
        rem(remote("y9", "Alpha")), // remote copy of a queued song
        rem(remote("y8", "Zeta", "A", "b")), // remote that is a queued library track
        lib(track("d", "Delta")),
        lib(track("d2", "Delta", "A", "g-d2")), // duplicate within the batch
        rem(remote("y7", "Epsilon")),
        rem({ ...remote("y6", "Eta"), streamable: false }),
      ],
      known,
    );
    expect(out.map((t) => t.track?.id ?? t.remote?.id)).toEqual(["d", "y7"]);
    // What was kept is now known too.
    expect(freshTracks([lib(track("d", "Delta")), rem(remote("y7", "Epsilon"))], known)).toEqual([]);
  });
});
