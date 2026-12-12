import { useMemo } from "react";
import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Download, ExternalLink, Library, Play } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { RemoteProvider, RemoteTrack } from "@/api/types";
import { albumTypeLabel, formatLongDuration, plural, providerLabel } from "@/lib/format";
import { playRemote } from "@/lib/playback";
import { alignTracks, firstStreamable, useAlbumSources } from "@/lib/albumSources";
import { PROVIDER_RANK } from "@/lib/remoteGroup";
import { ProviderBadge } from "@/components/library/Badges";
import { RemoteAlbumCard, RemoteTrackRow, remoteArtistPath } from "@/components/remote/RemoteItems";
import { acquire } from "@/components/remote/acquire";
import { Button, LinkButton } from "@/components/ui/Button";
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
  if (q.isPending) return <Loading />;
  if (q.isError || !a) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const playable = rows.map((r) => r.play).filter((t): t is RemoteTrack => !!t);
  const total = a.tracks.reduce((sum, t) => sum + (t.duration_ms ?? 0), 0);
  const albumSources = [{ album: a, score: 1 }, ...others];
  // Download from the best source that can be downloaded (Bandcamp > SoundCloud > YouTube).
  const downloadFrom = [...albumSources].filter((x) => x.album.provider !== "spotify").sort((x, y) => PROVIDER_RANK[x.album.provider] - PROVIDER_RANK[y.album.provider])[0]?.album ?? a;
  const inLibrary = albumSources.find((x) => x.album.library_album_id)?.album.library_album_id;
  return (
    <div>
      <div className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Cover url={a.artwork_url} alt={a.title} seed={a.id} size={512} className="w-48 shrink-0 self-center shadow-2xl shadow-black/50 sm:w-56 sm:self-auto" />
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex flex-wrap items-center gap-2 text-xs font-semibold text-white/80 uppercase">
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
              {a.year ? ` · ${a.year}` : ""} · {plural(a.tracks.length || a.track_count || 0, "track")}
              {total ? ` · ${formatLongDuration(total)}` : ""}
            </span>
          </div>
        </div>
      </div>
      <div className="mb-6 flex flex-wrap gap-2">
        {playable.length > 0 && (
          <Button variant="primary" size="lg" icon={<Play className="size-5 fill-current" />} onClick={() => playRemote(playable, "now")}>
            Play
          </Button>
        )}
        <Button
          size="lg"
          icon={<Download className="size-4" />}
          title={`Downloads from ${providerLabel(downloadFrom.provider)}`}
          onClick={() => void acquire(downloadFrom.provider, "album", downloadFrom.id, downloadFrom.title)}
        >
          Download album
        </Button>
        {inLibrary && (
          <LinkButton to={`/albums/${inLibrary}`} size="lg" variant="ghost" icon={<Library className="size-4" />}>
            In your library
          </LinkButton>
        )}
        <LinkButton href={a.url} size="lg" variant="ghost" icon={<ExternalLink className="size-4" />}>
          {providerLabel(a.provider)}
        </LinkButton>
      </div>
      {a.provider === "spotify" && playable.length === 0 && (
        <p className="mb-4 text-xs text-muted">Spotify is used for discovery only — playing or downloading finds each track on YouTube, SoundCloud or Bandcamp.</p>
      )}
      <div className="mb-8">
        {rows.map((r) => {
          // The row shows the source it plays from; list the others next to it.
          const shown = r.play ?? r.meta;
          const elsewhere = r.sources.filter((x) => !(x.provider === shown.provider && x.id === shown.id));
          return (
          <RemoteTrackRow
            key={`${r.meta.provider}:${r.meta.id}`}
            t={r.play ?? r.meta}
            index={r.play ? playable.indexOf(r.play) : undefined}
            list={playable}
            showCover={false}
            extra={
              elsewhere.length > 0 ? (
                <span className="hidden items-center gap-1 sm:inline-flex" title="Also available on">
                  {elsewhere.map((x) => (
                    <a key={`${x.provider}:${x.id}`} href={x.url} target="_blank" rel="noreferrer noopener" title={`Open on ${providerLabel(x.provider)}`} className="rounded opacity-60 hover:opacity-100 focus-visible:opacity-100">
                      <ProviderBadge provider={x.provider} />
                    </a>
                  ))}
                </span>
              ) : null
            }
          />
          );
        })}
      </div>
    </div>
  );
}

export function RemoteArtistPage() {
  const { provider: pp, id = "" } = useParams();
  const provider = asProvider(pp);
  const q = useQuery({ queryKey: qk.remoteArtist(provider, id), queryFn: () => api.remote.artist(provider, id), staleTime: 10 * 60_000 });
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const { artist, albums, top_tracks } = q.data;
  const playable = top_tracks.filter((t) => t.streamable);
  return (
    <div>
      <div className="mb-6 flex flex-col items-center gap-6 sm:flex-row sm:items-end">
        <ArtistImage url={artist.image_url} name={artist.name} size={512} className="size-40 shadow-2xl sm:size-52" />
        <div className="min-w-0 flex-1 text-center sm:text-left">
          <div className="mb-1 flex items-center justify-center gap-2 text-xs font-semibold text-white/80 uppercase sm:justify-start">
            Artist <ProviderBadge provider={artist.provider} />
          </div>
          <h1 dir="auto" className="text-4xl font-extrabold tracking-tight sm:text-6xl">
            {artist.name}
          </h1>
          <p className="mt-2 text-sm text-muted">
            {artist.followers ? `${Intl.NumberFormat(undefined, { notation: "compact" }).format(artist.followers)} followers` : ""}
            {artist.genres.length ? ` · ${artist.genres.slice(0, 4).join(", ")}` : ""}
          </p>
          <div className="mt-4 flex flex-wrap justify-center gap-2 sm:justify-start">
            {playable.length > 0 && (
              <Button variant="primary" icon={<Play className="size-4 fill-current" />} onClick={() => playRemote(playable, "now")}>
                Play top tracks
              </Button>
            )}
            {artist.library_artist_id && (
              <LinkButton to={`/artists/${artist.library_artist_id}`} icon={<Library className="size-4" />}>
                In your library
              </LinkButton>
            )}
            <LinkButton href={artist.url} variant="ghost" icon={<ExternalLink className="size-4" />}>
              {providerLabel(artist.provider)}
            </LinkButton>
          </div>
        </div>
      </div>
      {top_tracks.length > 0 && (
        <Section title="Top tracks">
          {top_tracks.slice(0, 10).map((t, i) => (
            <RemoteTrackRow key={`${t.provider}:${t.id}`} t={t} index={i} list={playable} />
          ))}
        </Section>
      )}
      {albums.length > 0 && (
        <Section title="Releases">
          <div className="grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-x-4 gap-y-6">
            {albums.map((a) => (
              <RemoteAlbumCard key={`${a.provider}:${a.id}`} a={a} />
            ))}
          </div>
        </Section>
      )}
    </div>
  );
}
