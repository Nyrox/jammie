import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/endpoints";
import type { RemoteArtist, RemoteArtistDetail, RemoteTrack } from "@/api/types";
import { groupAlbums, groupTracks, type AlbumGroup, type TrackGroup } from "@/lib/remoteGroup";

/** Name without case, accents, punctuation or a leading "the": "purity://filter" = "Purity Filter". */
export const artistKey = (s: string) =>
  s
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLocaleLowerCase()
    .replace(/^the\s+/, "")
    .replace(/[^\p{L}\p{N}]/gu, "");

export interface MergedArtist {
  details: RemoteArtistDetail[];
  albums: AlbumGroup[];
  tracks: TrackGroup[];
  playable: RemoteTrack[];
  image: string | null;
  genres: string[];
  followers: number;
  library: string | null;
}

/** One artist from several providers: releases grouped by title, top tracks by song. */
export function mergeArtist(details: RemoteArtistDetail[]): MergedArtist {
  const name = details[0]?.artist.name ?? "";
  const albums = groupAlbums(details.flatMap((d) => d.albums.map((a) => ({ ...a, artist: name }))));
  // One entry per song, whatever its length: the official video and the audio of a song differ
  // by more than a few seconds (an artist's top songs are never two versions of one title).
  const tracks = groupTracks(
    details.flatMap((d) => d.top_tracks),
    Number.POSITIVE_INFINITY,
  );
  // Every provider's best songs first.
  const rank = new Map<string, number>();
  for (const d of details) d.top_tracks.forEach((t, i) => rank.set(`${t.provider}:${t.id}`, Math.min(rank.get(`${t.provider}:${t.id}`) ?? i, i)));
  const best = (g: TrackGroup) => Math.min(...g.all.map((t) => rank.get(`${t.provider}:${t.id}`) ?? 99));
  tracks.sort((a, b) => best(a) - best(b));
  return {
    details,
    albums,
    tracks,
    playable: tracks.map((g) => g.all.find((t) => t.streamable)).filter((t): t is RemoteTrack => !!t),
    image: details.map((d) => d.artist.image_url).find(Boolean) ?? null,
    genres: [...new Set(details.flatMap((d) => d.artist.genres))],
    followers: Math.max(0, ...details.map((d) => d.artist.followers ?? 0)),
    library: details.map((d) => d.artist.library_artist_id).find(Boolean) ?? null,
  };
}

/** The online side of an artist found on these providers (fetched in parallel). */
export function useOnlineArtist(found: RemoteArtist[] | undefined) {
  return useQuery({
    queryKey: ["remote", "artist-merged", (found ?? []).map((a) => `${a.provider}:${a.id}`).join(",")],
    enabled: !!found?.length,
    staleTime: 10 * 60_000,
    queryFn: async () => {
      const details = await Promise.all(found!.map((a) => api.remote.artist(a.provider, a.id).catch(() => null)));
      return mergeArtist(details.filter((d): d is RemoteArtistDetail => !!d));
    },
  });
}
