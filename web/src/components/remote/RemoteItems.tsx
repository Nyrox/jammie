import { Link, useNavigate } from "react-router";
import { Check, Download, ExternalLink, MoreHorizontal, Play } from "lucide-react";
import type { RemoteAlbum, RemoteArtist, RemoteProvider, RemoteTrack } from "@/api/types";
import { api } from "@/api/endpoints";
import { formatDuration, providerLabel } from "@/lib/format";
import { playRemote } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useMenus } from "@/components/menus/menus";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { IconButton } from "@/components/ui/Button";
import { ProviderBadge } from "@/components/library/Badges";
import { PROVIDER_RANK } from "@/lib/remoteGroup";
import { acquire } from "./acquire";
import { notInterestedSongItems } from "@/lib/notInterested";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";

export function remoteAlbumPath(a: Pick<RemoteAlbum, "provider" | "id">): string {
  return `/remote/${a.provider}/albums/${encodeURIComponent(a.id)}`;
}
export function remoteArtistPath(a: Pick<RemoteArtist, "provider" | "id">): string {
  return `/remote/${a.provider}/artists/${encodeURIComponent(a.id)}`;
}

const artistKey = (s: string) => s.normalize("NFKC").toLocaleLowerCase().replace(/\s+/g, " ").trim();

/**
 * Open an artist known only by name from a remote track: the library artist if there is one,
 * else the artist's page on the track's provider, else a search for the name.
 */
export async function openArtistByName(provider: RemoteProvider | undefined, name: string, navigate: (to: string) => void): Promise<void> {
  const key = artistKey(name);
  try {
    const lib = await api.search.suggest(name, 8);
    const hit = lib.find((s) => s.kind === "artist" && artistKey(s.label) === key);
    if (hit) return navigate(`/artists/${hit.id}`);
    const res = await api.remote.search({ q: name, ...(provider ? { providers: provider } : {}), kinds: "artist", limit: 5 });
    const a = res.results.flatMap((r) => r.artists).find((x) => artistKey(x.name) === key);
    if (a) return navigate(a.library_artist_id ? `/artists/${a.library_artist_id}` : remoteArtistPath(a));
  } catch {
    // Fall through to a search.
  }
  navigate(`/search?q=${encodeURIComponent(name)}`);
}

/**
 * Open an album known by artist and title: the library's if it has it, else the album online
 * (merged across providers), else a search.
 */
export async function openAlbumByName(artist: string, album: string, navigate: (to: string) => void): Promise<void> {
  const [ak, tk] = [artistKey(artist), artistKey(album)];
  try {
    const lib = await api.search.suggest(`${artist} ${album}`, 8);
    const hit = lib.find((s) => s.kind === "album" && artistKey(s.label) === tk && artistKey(s.sublabel ?? "") === ak);
    if (hit) return navigate(`/albums/${hit.id}`);
    const res = await api.remote.search({ q: `${artist} ${album}`, kinds: "album", limit: 8 });
    const all = res.results.flatMap((r) => r.albums);
    const a = all.find((x) => artistKey(x.title) === tk && artistKey(x.artist) === ak) ?? all.find((x) => artistKey(x.title) === tk);
    if (a) return navigate(a.library_album_id ? `/albums/${a.library_album_id}` : remoteAlbumPath(a));
  } catch {
    // Fall through to a search.
  }
  navigate(`/search?tab=remote&q=${encodeURIComponent(`${artist} ${album}`)}`);
}

/** A remote track's artists, each opening that artist (see {@link openArtistByName}). */
export function RemoteArtistLinks({ t }: { t: RemoteTrack }) {
  const navigate = useNavigate();
  const names = t.artists.length > 0 ? t.artists : t.artist ? [t.artist] : [];
  // One credited artist: keep the display credit ("A feat. B" reads as the source wrote it).
  const shown = names.length <= 1 ? [t.artist || names[0] || ""] : names;
  return (
    <>
      {shown.map((n, i) => (
        <span key={`${n}-${i}`}>
          {i > 0 && ", "}
          <button
            type="button"
            dir="auto"
            onClick={(e) => {
              e.stopPropagation();
              void openArtistByName(t.provider, names.length <= 1 ? names[0] ?? n : n, navigate);
            }}
            className="hover:text-white hover:underline"
          >
            {n}
          </button>
        </span>
      ))}
    </>
  );
}

export function RemoteTrackRow({
  t,
  index,
  list,
  showCover = true,
  extra,
  sources,
  targetAlbumId,
  recommended = false,
}: {
  t: RemoteTrack;
  index?: number;
  /** Sibling tracks so "play" queues the rest. */
  list?: RemoteTrack[];
  showCover?: boolean;
  extra?: React.ReactNode;
  /** Every source of this track (including `t`): shown as one badge per provider, `t`'s highlighted. */
  sources?: RemoteTrack[];
  targetAlbumId?: string;
  /** A recommendation: the menu offers "Don't recommend this again". */
  recommended?: boolean;
}) {
  const menus = useMenus();
  const download = () => void acquire(t.provider, "track", t.id, t.title, targetAlbumId);
  const play = () => {
    if (list && index !== undefined) playRemote(list, "now", list.filter((x) => x.streamable).indexOf(t));
    else playRemote([t], "now");
  };
  return (
    <div
      className={cn("group flex h-[52px] items-center gap-3 rounded-md px-2 text-sm select-none hover:bg-white/6", !t.streamable && "cursor-default")}
      onContextMenu={(e) => menus.remote(e, [t], download, undefined, recommended ? notInterestedSongItems(t.artist, t.title) : undefined)}
      onDoubleClick={(e) => t.streamable && !fromInteractive(e) && play()}
      onClick={(e) => t.streamable && isCoarsePointer() && !fromInteractive(e) && play()}
    >
      {index !== undefined && !showCover && (
        <span className="flex w-6 shrink-0 justify-end text-muted tabular-nums">
          <span className={cn(t.streamable && "group-hover:hidden")}>{t.track_number ?? index + 1}</span>
          {t.streamable && (
            <button type="button" aria-label={`Play ${t.title}`} onClick={play} className="hidden text-white group-hover:block hover:text-accent">
              <Play className="size-4 fill-current" />
            </button>
          )}
        </span>
      )}
      {showCover && (
        <div className="relative shrink-0">
          <Cover url={t.artwork_url} alt={t.title} seed={t.id} size={64} className="size-10" rounded="rounded" />
          <button
            type="button"
            aria-label={`Play ${t.title}`}
            disabled={!t.streamable}
            onClick={play}
            className="absolute inset-0 flex items-center justify-center rounded bg-black/50 opacity-0 group-hover:opacity-100 disabled:hidden"
          >
            <Play className="size-4 fill-white" />
          </button>
        </div>
      )}
      <div className="min-w-0 flex-1">
        <div dir="auto" className="truncate font-medium">
          {t.title}
        </div>
        <div className="truncate text-xs text-muted">
          <RemoteArtistLinks t={t} />
          {t.album && (
            <>
              {" · "}
              {t.album_id ? (
                <Link
                  to={remoteAlbumPath({ provider: t.provider, id: t.album_id })}
                  dir="auto"
                  className="hover:text-white hover:underline"
                >
                  {t.album}
                </Link>
              ) : (
                <span dir="auto">{t.album}</span>
              )}
            </>
          )}
        </div>
      </div>
      {extra}
      <SourceBadges active={t} sources={sources} />
      {t.library_track_id && (
        <Link to={`/tracks/${t.library_track_id}`} title="In your library" aria-label="In your library" className="rounded text-emerald-400 hover:text-emerald-300">
          <Check className="size-4" />
        </Link>
      )}
      <span className="w-12 shrink-0 text-right text-xs text-muted tabular-nums">{formatDuration(t.duration_ms)}</span>
      <IconButton size="sm" label="Download to library" onClick={download} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100">
        <Download className="size-4" />
      </IconButton>
      <IconButton
        size="sm"
        label="More actions"
        onClick={(e) => menus.remote(e, [t], download, undefined, recommended ? notInterestedSongItems(t.artist, t.title) : undefined)}
        className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
      >
        <MoreHorizontal className="size-4" />
      </IconButton>
    </div>
  );
}

/**
 * One badge per provider a track is on, in a fixed order. The source that plays (`active`) is
 * highlighted; the others are dimmed links to that provider's copy.
 */
export function SourceBadges({ active, sources }: { active: RemoteTrack; sources?: RemoteTrack[] }) {
  const byProvider = new Map<string, RemoteTrack>([[active.provider, active]]);
  for (const s of sources ?? []) if (!byProvider.has(s.provider)) byProvider.set(s.provider, s);
  const list = [...byProvider.values()].sort((a, b) => PROVIDER_RANK[a.provider] - PROVIDER_RANK[b.provider]);
  if (list.length === 1) return <ProviderBadge provider={active.provider} />;
  return (
    <span className="inline-flex items-center gap-1">
      {list.map((s) =>
        s === active ? (
          <span key={s.provider} title={`Plays from ${providerLabel(s.provider)}`}>
            <ProviderBadge provider={s.provider} />
          </span>
        ) : (
          <a
            key={s.provider}
            href={s.url}
            target="_blank"
            rel="noreferrer noopener"
            title={`Also on ${providerLabel(s.provider)}`}
            className="hidden rounded opacity-35 grayscale hover:opacity-100 hover:grayscale-0 focus-visible:opacity-100 sm:inline-flex"
          >
            <ProviderBadge provider={s.provider} />
          </a>
        ),
      )}
    </span>
  );
}

export function RemoteAlbumCard({ a, subtitle }: { a: RemoteAlbum; subtitle?: React.ReactNode }) {
  const menus = useMenus();
  return (
    <div className="group relative w-full min-w-0" onContextMenu={(e) => menus.remoteAlbum(e, a)}>
      <Link to={remoteAlbumPath(a)} className="block">
        <div className="relative overflow-hidden rounded-lg shadow-lg shadow-black/30">
          <Cover url={a.artwork_url} alt={a.title} seed={a.id} className="w-full transition group-hover:brightness-75" />
          <ProviderBadge provider={a.provider} className="absolute top-1.5 left-1.5" />
          {a.library_album_id && (
            <span className="absolute top-1.5 right-1.5 rounded-full bg-emerald-500/90 p-1" title="In your library">
              <Check className="size-3 text-black" />
            </span>
          )}
        </div>
      </Link>
      <div className="mt-2 flex min-w-0 items-start gap-1">
        <div className="min-w-0 flex-1">
          <Link to={remoteAlbumPath(a)} dir="auto" className="block truncate text-sm font-semibold hover:underline">
            {a.title}
          </Link>
          <div className="truncate text-xs text-muted">
            {subtitle ?? (
              <>
                {a.artist_id ? (
                  <Link to={remoteArtistPath({ provider: a.provider, id: a.artist_id })} dir="auto" className="hover:text-white hover:underline">
                    {a.artist}
                  </Link>
                ) : (
                  <span dir="auto">{a.artist}</span>
                )}
                {a.year ? ` · ${a.year}` : ""}
                {a.track_count ? ` · ${a.track_count} tracks` : ""}
              </>
            )}
          </div>
        </div>
        <button
          type="button"
          aria-label={`More actions for ${a.title}`}
          title="More actions"
          onClick={(e) => menus.remoteAlbum(e, a)}
          className="mt-0.5 rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
        >
          <MoreHorizontal className="size-4" />
        </button>
      </div>
    </div>
  );
}

export function RemoteArtistCard({ a }: { a: RemoteArtist }) {
  const to = a.library_artist_id ? `/artists/${a.library_artist_id}` : remoteArtistPath(a);
  return (
    <Link to={to} className="group block w-full min-w-0 text-center">
      <ArtistImage url={a.image_url} name={a.name} className="w-full shadow-lg shadow-black/30 transition group-hover:brightness-75" />
      <div dir="auto" className="mt-2 truncate text-sm font-semibold group-hover:underline">
        {a.name}
      </div>
      <div className="truncate text-xs text-muted">
        {providerLabel(a.provider)}
        {a.followers ? ` · ${Intl.NumberFormat(undefined, { notation: "compact" }).format(a.followers)} followers` : ""}
        {a.library_artist_id ? " · in library" : ""}
      </div>
    </Link>
  );
}

export function SourceLink({ url, className }: { url: string; className?: string }) {
  return (
    <a href={url} target="_blank" rel="noreferrer noopener" className={cn("inline-flex items-center gap-1 text-xs text-muted hover:text-white", className)}>
      Open <ExternalLink className="size-3" />
    </a>
  );
}
