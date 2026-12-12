import { describe, expect, it } from "vitest";
import type { RemoteTrack } from "@/api/types";
import { groupTracks, normalizeTitle } from "./remoteGroup";

const t = (p: Partial<RemoteTrack>): RemoteTrack => ({
  provider: "youtube",
  id: Math.random().toString(36),
  url: "",
  title: "",
  artist: "",
  artists: [],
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
  ...p,
});

describe("normalizeTitle", () => {
  it("strips video noise and punctuation", () => {
    expect(normalizeTitle("Sometimes (Official Video)")).toBe("sometimes");
    expect(normalizeTitle("Ｓｏｍｅｔｉｍｅｓ!")).toBe("sometimes");
  });
  it("keeps non-latin text", () => {
    expect(normalizeTitle("夜に駆ける【Official Music Video】")).toBe("夜に駆ける");
    expect(normalizeTitle("Кино — Группа крови")).toBe("кино группа крови");
  });
});

describe("groupTracks", () => {
  it("merges the same song across providers", () => {
    const g = groupTracks([
      t({ provider: "youtube", title: "My Bloody Valentine - Sometimes (Official Audio)", artist: "My Bloody Valentine", artists: ["My Bloody Valentine"] }),
      t({ provider: "bandcamp", title: "Sometimes", artist: "My Bloody Valentine", artists: ["My Bloody Valentine"], duration_ms: 201_500 }),
      t({ provider: "spotify", title: "Sometimes", artist: "My Bloody Valentine", artists: ["My Bloody Valentine"], streamable: false }),
    ]);
    expect(g).toHaveLength(1);
    expect(g[0].primary.provider).toBe("bandcamp");
    expect(g[0].all.map((x) => x.provider)).toEqual(["bandcamp", "youtube", "spotify"]);
  });
  it("keeps different durations apart (live vs studio)", () => {
    const g = groupTracks([
      t({ title: "Song", artist: "A", artists: ["A"], duration_ms: 180_000 }),
      t({ title: "Song", artist: "A", artists: ["A"], duration_ms: 320_000 }),
    ]);
    expect(g).toHaveLength(2);
  });
});
