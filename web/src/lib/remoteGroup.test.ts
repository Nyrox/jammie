import { describe, expect, it } from "vitest";
import type { RemoteTrack } from "@/api/types";
import { groupTracks, normalizeTitle, rankTracks } from "./remoteGroup";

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
  it("matches noise words only as whole words", () => {
    // "…sehd" ends in "hd", "Mvula" starts with "mv": neither bracket is noise.
    expect(normalizeTitle("money machine (sheshsheshsehsehd Remix)")).toBe("money machine sheshsheshsehsehd remix");
    expect(normalizeTitle("Song (Mvula Remix)")).toBe("song mvula remix");
    expect(normalizeTitle("Song [HD]")).toBe("song");
    expect(normalizeTitle("Song (Lyrics)")).toBe("song");
  });
  it("keeps brackets that name another version", () => {
    expect(normalizeTitle("Song (Official Remix)")).toBe("song official remix");
    expect(normalizeTitle("Song (Live Video)")).toBe("song live video");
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
  it("keeps a remix apart from the original when the remix has no duration", () => {
    const g = groupTracks([
      t({ provider: "youtube", title: "money machine", artist: "100 gecs", artists: ["100 gecs", "Laura Les", "Dylan Brady"], duration_ms: 115_000 }),
      t({ provider: "bandcamp", title: "money machine (sheshsheshsehsehd Remix)", artist: "100 gecs", artists: ["100 gecs"], duration_ms: null }),
    ]);
    expect(g).toHaveLength(2);
    expect(g[0].primary.title).toBe("money machine");
  });
  it("keeps different durations apart (live vs studio)", () => {
    const g = groupTracks([
      t({ title: "Song", artist: "A", artists: ["A"], duration_ms: 180_000 }),
      t({ title: "Song", artist: "A", artists: ["A"], duration_ms: 320_000 }),
    ]);
    expect(g).toHaveLength(2);
  });
});

describe("rankTracks", () => {
  it("puts the exact match first, whichever provider found it", () => {
    const q = "fucking shit computer stupid computer stupid shit";
    const groups = groupTracks([
      t({ provider: "youtube", title: "Stupid Computer (Official Video)", artist: "Somebody" }),
      t({ provider: "youtube", title: "computer shit compilation", artist: "Funny Clips" }),
      t({ provider: "soundcloud", title: "fucking shit computer stupid computer stupid shit", artist: "someone" }),
    ]);
    expect(rankTracks(groups, q)[0].primary.provider).toBe("soundcloud");
  });

  it("prefers results containing every searched word, then fewer extra words", () => {
    const groups = groupTracks([
      t({ title: "Hello", artist: "Other" }),
      t({ title: "Hello Echo (feat. Bestley) extended club remix", artist: "Kiwi" }),
      t({ title: "Hello Echo", artist: "Kiwi" }),
    ]);
    expect(rankTracks(groups, "kiwi hello echo").map((g) => g.primary.title)).toEqual([
      "Hello Echo",
      "Hello Echo (feat. Bestley) extended club remix",
      "Hello",
    ]);
  });
});
