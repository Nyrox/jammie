import { CardGrid } from "@/components/library/Cards";
import { useShowMore } from "@/components/ui/ShowMore";
import { PlayCircle, ShuffleButton } from "@/components/library/ListControls";
import { useMemo } from "react";
import { Link, Navigate, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Download, ExternalLink, Library, Radio } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { RemoteProvider, RemoteTrack } from "@/api/types";
import { albumTypeLabel, formatLongDuration, plural, providerLabel } from "@/lib/format";
import { playRemote, startRadio } from "@/lib/playback";
import { alignTracks, firstStreamable, useAlbumSources } from "@/lib/albumSources";
import { PROVIDER_RANK } from "@/lib/remoteGroup";
import { artistKey, mergeArtist, useOnlineArtist, type MergedArtist } from "@/lib/onlineArtist";
import { ProviderBadge } from "@/components/library/Badges";
import { RemoteAlbumCard, RemoteTrackRow, remoteArtistPath } from "@/components/remote/RemoteItems";
import { acquire } from "@/components/remote/acquire";
import { IconButton, IconLinkButton } from "@/components/ui/Button";
import { InfoTip } from "@/components/ui/InfoTip";
import { ArtistImage, Cover, ErrorState, Loading, Section } from "@/components/ui/Misc";

const PROVIDERS: RemoteProvider[] = ["youtube", "soundcloud", "bandcamp", "spotify"];
function asProvider(p: string | undefined): RemoteProvider {
  return PROVIDERS.includes(p as RemoteProvider) ? (p as RemoteProvider) : "youtube";
}

/** One row of the merged album: our metadata, the source it plays from, and every source it's on. */
interface MergedRow {
  meta: RemoteTrack;
  /** What plays: `meta`'s source if streamable, else the best other source (with `meta`'s tags). */
  play: RemoteTrack | null;
  sources: RemoteTrack[];
}

export function RemoteAlbumPage() {
  const { provider: pp, id = "" } = useParams();
  const provider = asProvider(pp);
  const q = useQuery({ queryKey: qk.remoteAlbum(provider, id), queryFn: () => api.remote.album(provider, id), staleTime: 10 * 60_000 });
  const a = q.data;
  // The same album on the other providers, merged into this view track by track.
  const { sources: others } = useAlbumSources(
    { title: a?.title ?? "", artist: a?.artist ?? "", year: a?.year, trackCount: a?.tracks.length || a?.track_count },
    !!a,
    a ? { provider: a.provider, id: a.id } : undefined,
  );
  const rows = useMemo<MergedRow[]>(() => {
    if (!a) return [];
    const slots = a.tracks.map((t) => ({ title: t.title, disc: t.disc_number, track: t.track_number, durationMs: t.duration_ms }));
    const aligned = others.map((o) => alignTracks(slots, o.album.tracks));
    return a.tracks.map((meta, i) => {
      const alts = aligned.map((al) => al[i]).filter((x): x is RemoteTrack => !!x);
      alts.sort((x, y) => PROVIDER_RANK[x.provider] - PROVIDER_RANK[y.provider]);
      const best = firstStreamable([meta, ...alts]);
      // Keep this album's tags on whatever plays, so the queue shows clean titles.
      const play = best && best !== meta ? { ...best, title: meta.title, artist: meta.artist, artists: meta.artists, album: meta.album, track_number: meta.track_number, disc_number: meta.disc_number, artwork_url: meta.artwork_url ?? best.artwork_url } : best;
      return { meta, play, sources: [meta, ...alts] };
    });
  }, [a, others]);
  // One album, one page: the library's, when the library has it.
  const libMatch = useQuery({
    queryKey: ["remote", "album-in-library", provider, id, a?.title, a?.artist],
    enabled: !!a && !a.library_album_id,
    staleTime: 10 * 60_000,
    queryFn: async () => {
      const hits = await api.search.suggest(`${a!.artist} ${a!.title}`, 8).catch(() => []);
      return hits.find((x) => x.kind === "album" && artistKey(x.label) === artistKey(a!.title) && artistKey(x.sublabel ?? "") === artistKey(a!.artist))?.id ?? null;
    },
  });
  if (q.isPending) return <Loading />;
  if (q.isError || !a) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const playable = rows.map((r) => r.play).filter((t): t is RemoteTrack => !!t);
  const total = a.tracks.reduce((sum, t) => sum + (t.duration_ms ?? 0), 0);
  const albumSources = [{ album: a, score: 1 }, ...others];
  // Download from the best source that can be downloaded (Bandcamp > SoundCloud > YouTube).
  const downloadFrom = [...albumSources].filter((x) => x.album.provider !== "spotify").sort((x, y) => PROVIDER_RANK[x.album.provider] - PROVIDER_RANK[y.album.provider])[0]?.album ?? a;
  const inLibrary = albumSources.find((x) => x.album.library_album_id)?.album.library_album_id;
  const library = inLibrary ?? libMatch.data;
  if (library) return <Navigate to={`/albums/${library}`} replace />;
  return (
    <div>
      <div className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Cover url={a.artwork_url} alt={a.title} seed={a.id} size={512} className="w-48 shrink-0 self-center shadow-2xl shadow-black/50 sm:w-56 sm:self-auto" />
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex flex-wrap items-center gap-2 text-xs font-semibold tracking-wide text-white/80 uppercase">
            {a.album_type ? albumTypeLabel(a.album_type) : "Album"}
            <span className="inline-flex items-center gap-1 normal-case" title="Sources of this album">
              {albumSources.map(({ album: x, score }) =>
                x === a ? (
                  <ProviderBadge key={`${x.provider}:${x.id}`} provider={x.provider} />
                ) : (
                  <Link
                    key={`${x.provider}:${x.id}`}
                    to={`/remote/${x.provider}/albums/${encodeURIComponent(x.id)}`}
                    title={`${providerLabel(x.provider)}: ${Math.round(score * 100)}% match`}
                    className="opacity-70 hover:opacity-100"
                  >
                    <ProviderBadge provider={x.provider} />
                  </Link>
                ),
              )}
            </span>
            {a.provider === "spotify" && playable.length === 0 && (
              <InfoTip text="Spotify is used for discovery only: playing or downloading finds each song on YouTube, SoundCloud or Bandcamp." />
            )}
          </div>
          <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
            {a.title}
          </h1>
          <div className="mt-2 text-sm">
            {a.artist_id ? (
              <Link to={remoteArtistPath({ provider: a.provider, id: a.artist_id })} dir="auto" className="font-semibold hover:underline">
                {a.artist}
              </Link>
            ) : (
              <span dir="auto" className="font-semibold">
                {a.artist}
              </span>
            )}
            <span className="text-muted">
              {a.year ? ` · ${a.year}` : ""} · {plural(a.tracks.length || a.track_count || 0, "song")}
              {total ? ` · ${formatLongDuration(total)}` : ""}
            </span>
          </div>
        </div>
      </div>
      <div className="mb-6 flex flex-wrap items-center gap-2">
        <PlayButtons tracks={playable} label={a.title} />
        <IconButton size="lg" label={`Download to library (from ${providerLabel(downloadFrom.provider)})`} onClick={() => void acquire(downloadFrom.provider, "album", downloadFrom.id, downloadFrom.title)}>
          <Download className="size-5" />
        </IconButton>
        {inLibrary && (
          <IconLinkButton size="lg" label="Show in library" to={`/albums/${inLibrary}`}>
            <Library className="size-5" />
          </IconLinkButton>
        )}
        <IconLinkButton size="lg" label={`Open on ${providerLabel(a.provider)}`} href={a.url}>
          <ExternalLink className="size-5" />
        </IconLinkButton>
      </div>
      <div className="mb-8">
        {rows.map((r, i) => {
          // Badges: every source once, the one that plays highlighted.
          const shown = r.play ?? r.meta;
          const sources = r.sources.map((x) => (x.provider === shown.provider && x.id === shown.id ? shown : x));
          return (
          <RemoteTrackRow
            key={`${r.meta.provider}:${r.meta.id}`}
            t={r.play ?? r.meta}
            index={i}
            list={playable}
            showCover={false}
            showAlbum={false}
            sources={sources}
          />
          );
        })}
      </div>
    </div>
  );
}

/**
 * An artist that isn't in the library, merged across providers (the same artist, exact name, on
 * the others). An artist in the library has one page, its library page: this redirects there.
 */
export function RemoteArtistPage() {
  const { provider: pp, id = "" } = useParams();
  const provider = asProvider(pp);
  const q = useQuery({ queryKey: qk.remoteArtist(provider, id), queryFn: () => api.remote.artist(provider, id), staleTime: 10 * 60_000 });
  const name = q.data?.artist.name ?? "";
  // The same artist elsewhere, and in the library.
  const found = useQuery({
    queryKey: ["remote", "artist-elsewhere", provider, id, name],
    enabled: !!name,
    staleTime: 10 * 60_000,
    queryFn: async () => {
      const key = artistKey(name);
      const [res, lib] = await Promise.all([api.remote.search({ q: name, kinds: "artist", limit: 5 }), api.search.suggest(name, 8).catch(() => [])]);
      const others = res.results.filter((r) => r.provider !== provider).flatMap((r) => r.artists.filter((a) => artistKey(a.name) === key).slice(0, 1));
      const library = lib.find((x) => x.kind === "artist" && artistKey(x.label) === key)?.id ?? null;
      return { others, library };
    },
  });
  const seeds = q.data && found.data ? [q.data.artist, ...found.data.others] : undefined;
  const merged = useOnlineArtist(seeds);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const library = q.data.artist.library_artist_id ?? found.data?.library ?? merged.data?.library;
  if (library) return <Navigate to={`/artists/${library}`} replace />;
  const m = merged.data ?? mergeArtist([q.data]);
  const { artist } = q.data;
  return (
    <div>
      <div className="mb-6 flex flex-col items-center gap-6 sm:flex-row sm:items-end">
        <ArtistImage url={m.image} name={artist.name} size={512} className="size-40 shadow-2xl shadow-black/50 sm:size-52" />
        <div className="min-w-0 flex-1 text-center sm:text-left">
          <div className="mb-1 flex items-center justify-center gap-2 text-xs font-semibold tracking-wide text-white/80 uppercase sm:justify-start">
            Artist
            {m.details.map((d) => (
              <a key={d.artist.provider} href={d.artist.url} target="_blank" rel="noreferrer noopener" title={`Open on ${providerLabel(d.artist.provider)}`} className="inline-flex hover:brightness-125">
                <ProviderBadge provider={d.artist.provider} />
              </a>
            ))}
          </div>
          <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
            {artist.name}
          </h1>
          <p className="mt-2 text-sm text-muted">
            {m.followers ? `${Intl.NumberFormat(undefined, { notation: "compact" }).format(m.followers)} followers` : ""}
            {m.genres.length ? `${m.followers ? " · " : ""}${m.genres.slice(0, 4).join(", ")}` : ""}
          </p>
        </div>
      </div>
      <div className="mb-6 flex flex-wrap items-center gap-2">
        <PlayButtons tracks={m.playable} label={artist.name} />
      </div>
      <OnlineTopTracks m={m} />
      {m.albums.length > 0 && (
        <Section title="Releases">
          <CardGrid>
            {m.albums.map((g) => (
              <RemoteAlbumCard
                key={g.key}
                a={g.primary}
                sources={g.all}
                subtitle={[g.primary.year, g.primary.track_count ? plural(g.primary.track_count, "song") : null].filter(Boolean).join(" · ") || undefined}
              />
            ))}
          </CardGrid>
        </Section>
      )}
    </div>
  );
}

/** Play, Shuffle and Start radio for online songs (an album's, an artist's top songs). */
function PlayButtons({ tracks, label }: { tracks: RemoteTrack[]; label: string }) {
  if (tracks.length === 0) return null;
  return (
    <>
      <PlayCircle onClick={() => playRemote(tracks, "now")} />
      <ShuffleButton onClick={() => playRemote([...tracks].sort(() => Math.random() - 0.5), "now")} />
      <IconButton
        size="lg"
        label="Start radio"
        onClick={() => void startRadio([], { similar_to: tracks.slice(0, 5).map((t) => ({ title: t.title, artist: t.artist })) }, label)}
      >
        <Radio className="size-5" />
      </IconButton>
    </>
  );
}

/** An artist's top tracks across providers, each song once (owned ones marked). */
export function OnlineTopTracks({ m }: { m: MergedArtist }) {
  const more = useShowMore(m.tracks.length, 10);
  if (m.tracks.length === 0) return null;
  return (
    <Section title="Top songs" action={m.playable.length > 0 && <PlayCircle size="sm" label="Play all" onClick={() => playRemote(m.playable, "now")} />}>
      {m.tracks.slice(0, more.limit).map((g, i) => (
        <RemoteTrackRow key={g.key} t={g.primary} index={i} list={m.playable} sources={g.all} />
      ))}
      {more.control}
    </Section>
  );
}
