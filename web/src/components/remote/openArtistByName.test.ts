import { beforeEach, describe, expect, it, vi } from "vitest";

const suggest = vi.fn();
const search = vi.fn();
vi.mock("@/api/endpoints", () => ({ api: { search: { suggest: (...a: unknown[]) => suggest(...a) }, remote: { search: (...a: unknown[]) => search(...a) } } }));

const { openArtistByName } = await import("./RemoteItems");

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
