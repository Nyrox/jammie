import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Download, ExternalLink, Library, Play } from "lucide-react";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { RemoteProvider } from "@/api/types";
import { albumTypeLabel, formatLongDuration, plural, providerLabel } from "@/lib/format";
import { playRemote } from "@/lib/playback";
import { ProviderBadge } from "@/components/library/Badges";
import { RemoteAlbumCard, RemoteTrackRow, remoteArtistPath, SourceLink } from "@/components/remote/RemoteItems";
import { acquire } from "@/components/remote/acquire";
import { Button } from "@/components/ui/Button";
import { ArtistImage, Cover, ErrorState, Loading, Section } from "@/components/ui/Misc";

const PROVIDERS: RemoteProvider[] = ["youtube", "soundcloud", "bandcamp", "spotify"];
function asProvider(p: string | undefined): RemoteProvider {
  return PROVIDERS.includes(p as RemoteProvider) ? (p as RemoteProvider) : "youtube";
}

export function RemoteAlbumPage() {
  const { provider: pp, id = "" } = useParams();
  const provider = asProvider(pp);
  const q = useQuery({ queryKey: qk.remoteAlbum(provider, id), queryFn: () => api.remote.album(provider, id), staleTime: 10 * 60_000 });
  const others = useQuery({
    queryKey: ["resolve-album", q.data?.title, q.data?.artist],
    queryFn: () => api.remote.resolveAlbum({ title: q.data!.title, artist: q.data!.artist, ...(q.data!.year ? { year: q.data!.year } : {}) }),
    enabled: !!q.data,
    staleTime: 10 * 60_000,
  });
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const a = q.data;
  const playable = a.tracks.filter((t) => t.streamable);
  const total = a.tracks.reduce((s, t) => s + (t.duration_ms ?? 0), 0);
  const alternatives = (others.data ?? []).filter((r) => !(r.album.provider === a.provider && r.album.id === a.id));
  return (
    <div>
      <div className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Cover url={a.artwork_url} alt={a.title} seed={a.id} size={512} className="w-48 shrink-0 self-center shadow-2xl shadow-black/50 sm:w-56 sm:self-auto" />
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex items-center gap-2 text-xs font-semibold text-white/80 uppercase">
            {a.album_type ? albumTypeLabel(a.album_type) : "Album"} <ProviderBadge provider={a.provider} />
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
        <Button size="lg" icon={<Download className="size-4" />} onClick={() => void acquire(a.provider, "album", a.id, a.title)}>
          Download album
        </Button>
        {a.library_album_id && (
          <Link to={`/albums/${a.library_album_id}`}>
            <Button size="lg" variant="ghost" icon={<Library className="size-4" />}>
              In your library
            </Button>
          </Link>
        )}
        <a href={a.url} target="_blank" rel="noreferrer noopener">
          <Button size="lg" variant="ghost" icon={<ExternalLink className="size-4" />}>
            {providerLabel(a.provider)}
          </Button>
        </a>
      </div>
      {a.provider === "spotify" && (
        <p className="mb-4 text-xs text-muted">Spotify is used for discovery only — playing or downloading finds each track on YouTube, SoundCloud or Bandcamp.</p>
      )}
      <div className="mb-8">
        {a.tracks.map((t, i) => (
          <RemoteTrackRow key={`${t.provider}:${t.id}`} t={t} index={i} list={playable} showCover={false} />
        ))}
      </div>
      {alternatives.length > 0 && (
        <Section title="Also available from">
          <ul className="space-y-1">
            {alternatives.map((r) => (
              <li key={`${r.album.provider}:${r.album.id}`} className="flex items-center gap-3 rounded-lg px-2 py-1.5 hover:bg-white/5">
                <Cover url={r.album.artwork_url} alt="" seed={r.album.id} size={64} className="size-10" rounded="rounded" />
                <div className="min-w-0 flex-1">
                  <Link to={`/remote/${r.album.provider}/albums/${encodeURIComponent(r.album.id)}`} dir="auto" className="block truncate text-sm hover:underline">
                    {r.album.title}
                  </Link>
                  <div className="truncate text-xs text-muted" title={r.reasons.join("\n")}>
                    {Math.round(r.score * 100)}% match · {r.album.track_count ?? "?"} tracks
                  </div>
                </div>
                <ProviderBadge provider={r.album.provider} />
                <SourceLink url={r.album.url} />
              </li>
            ))}
          </ul>
        </Section>
      )}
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
              <Link to={`/artists/${artist.library_artist_id}`}>
                <Button icon={<Library className="size-4" />}>In your library</Button>
              </Link>
            )}
            <a href={artist.url} target="_blank" rel="noreferrer noopener">
              <Button variant="ghost" icon={<ExternalLink className="size-4" />}>
                {providerLabel(artist.provider)}
              </Button>
            </a>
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
