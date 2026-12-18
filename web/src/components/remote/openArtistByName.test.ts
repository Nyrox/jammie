import { beforeEach, describe, expect, it, vi } from "vitest";

const suggest = vi.fn();
const search = vi.fn();
const artist = vi.fn();
vi.mock("@/api/endpoints", () => ({
  api: {
    search: { suggest: (...a: unknown[]) => suggest(...a) },
    remote: { search: (...a: unknown[]) => search(...a), artist: (...a: unknown[]) => artist(...a) },
  },
}));
const playArtist = vi.fn();
const playRemote = vi.fn();
vi.mock("@/lib/playback", () => ({ playArtist: (...a: unknown[]) => playArtist(...a), playRemote: (...a: unknown[]) => playRemote(...a) }));

const { openArtistByName, playNamedArtist } = await import("./RemoteItems");

describe("openArtistByName", () => {
  beforeEach(() => {
    suggest.mockReset();
    search.mockReset();
  });

  it("prefers the library artist", async () => {
    suggest.mockResolvedValue([{ kind: "artist", id: "a1", label: "Charli XCX" }]);
    const nav = vi.fn();
    await openArtistByName("youtube", "Charli xcx", nav);
    expect(nav).toHaveBeenCalledWith("/artists/a1");
    expect(search).not.toHaveBeenCalled();
  });

  it("then the artist on the track's provider, by exact name", async () => {
    suggest.mockResolvedValue([]);
    search.mockResolvedValue({ results: [{ artists: [{ provider: "youtube", id: "UCx", name: "dogbby07", library_artist_id: null }, { provider: "youtube", id: "UCy", name: "dog", library_artist_id: null }] }] });
    const nav = vi.fn();
    await openArtistByName("youtube", "dog", nav);
    expect(search).toHaveBeenCalledWith({ q: "dog", providers: "youtube", kinds: "artist", limit: 5 });
    expect(nav).toHaveBeenCalledWith("/remote/youtube/artists/UCy");
  });

  it("else searches for the name", async () => {
    suggest.mockRejectedValue(new Error("offline"));
    const nav = vi.fn();
    await openArtistByName("soundcloud", "A & B", nav);
    expect(nav).toHaveBeenCalledWith("/search?q=A%20%26%20B");
  });
});

describe("playNamedArtist", () => {
  beforeEach(() => {
    suggest.mockReset();
    search.mockReset();
    artist.mockReset();
    playArtist.mockReset();
    playRemote.mockReset();
  });

  it("plays the library artist found by name", async () => {
    suggest.mockResolvedValue([{ kind: "artist", id: "a1", label: "Charli XCX" }]);
    await playNamedArtist({ name: "Charli xcx" });
    expect(playArtist).toHaveBeenCalledWith("a1", "now");
  });

  it("else the top songs of the artist found online", async () => {
    suggest.mockResolvedValue([]);
    search.mockResolvedValue({ results: [{ artists: [{ provider: "deezer", id: "42", name: "dog", library_artist_id: null }] }] });
    artist.mockResolvedValue({ top_tracks: [{ id: "t" }] });
    await playNamedArtist({ name: "dog" });
    expect(search).toHaveBeenCalledWith({ q: "dog", kinds: "artist", limit: 5 });
    expect(artist).toHaveBeenCalledWith("deezer", "42");
    expect(playRemote).toHaveBeenCalledWith([{ id: "t" }], "now");
  });
});
