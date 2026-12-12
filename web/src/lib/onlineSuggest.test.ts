import { describe, expect, it } from "vitest";
import type { RemoteAlbum, RemoteArtist, RemoteProvider, RemoteTrack } from "@/api/types";
import { onlineSuggestions } from "./onlineSuggest";

const artist = (provider: RemoteProvider, name: string, inLibrary = false): RemoteArtist => ({
  provider, id: `${provider}-${name}`, url: "", name, image_url: null, followers: null, genres: [], library_artist_id: inLibrary ? "lib" : null,
});
const album = (provider: RemoteProvider, title: string, artistName = "Charli xcx"): RemoteAlbum =>
  ({ provider, id: `${provider}-${title}`, url: "", title, artist: artistName, artist_id: null, year: null, release_date: null, artwork_url: null, track_count: null, album_type: null, library_album_id: null }) as RemoteAlbum;
const track = (provider: RemoteProvider, title: string, inLibrary = false): RemoteTrack => ({
  provider, id: `${provider}-${title}`, url: "", title, artist: "Charli xcx", artists: ["Charli xcx"], album: null, album_id: null, duration_ms: null,
  artwork_url: null, isrc: null, track_number: null, disc_number: null, year: null, streamable: provider !== "spotify", library_track_id: inLibrary ? "lib" : null,
});

describe("onlineSuggestions", () => {
  it("is empty without results", () => {
    expect(onlineSuggestions(undefined)).toEqual([]);
  });

  it("mixes providers, drops library items and cross-provider duplicates", () => {
    const res = {
      results: [
        { provider: "spotify" as const, error: null, artists: [artist("spotify", "Charli xcx")], albums: [album("spotify", "BRAT")], tracks: [track("spotify", "360"), track("spotify", "Apple", true)] },
        { provider: "youtube" as const, error: null, artists: [artist("youtube", "charli XCX"), artist("youtube", "Troye Sivan", true)], albums: [album("youtube", "Brat")], tracks: [track("youtube", "360"), track("youtube", "Von dutch")] },
      ],
    };
    const out = onlineSuggestions(res);
    expect(out.map((o) => `${o.kind}:${o.item.provider}:${o.label}`)).toEqual([
      "artist:youtube:charli XCX",
      "album:youtube:Brat",
      "track:youtube:360",
      "track:youtube:Von dutch",
    ]);
  });
});
