import { Link, useNavigate } from "react-router";
import { Check, Download, ExternalLink, MoreHorizontal, Play } from "lucide-react";
import type { RemoteAlbum, RemoteArtist, RemoteProvider, RemoteTrack } from "@/api/types";
import { api } from "@/api/endpoints";
import { formatDuration, plural, providerLabel } from "@/lib/format";
import { playArtist, playRemote } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useMenus, type NamedArtist } from "@/components/menus/menus";
import { CardPlayButton } from "@/components/library/CardPlayButton";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { IconButton } from "@/components/ui/Button";
import { ProviderBadge } from "@/components/library/Badges";
import { PROVIDER_RANK } from "@/lib/remoteGroup";
import { acquire } from "./acquire";
import { notInterestedSongItems } from "@/lib/notInterested";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
import { errorMessage } from "@/api/client";
import { toastFor } from "@/lib/notify";

const toast = toastFor("playback");

export function remoteAlbumPath(a: Pick<RemoteAlbum, "provider" | "id">): string {
  return `/remote/${a.provider}/albums/${encodeURIComponent(a.id)}`;
}
export function remoteArtistPath(a: Pick<RemoteArtist, "provider" | "id">): string {
  return `/remote/${a.provider}/artists/${encodeURIComponent(a.id)}`;
}

const artistKey = (s: string) => s.normalize("NFKC").toLocaleLowerCase().replace(/\s+/g, " ").trim();

/**
 * Find an artist known only by name: the library artist if there is one, else the artist with
 * exactly that name online (on `provider` when given). Null when neither turns up.
 */
async function findArtistByName(provider: RemoteProvider | undefined, name: string): Promise<{ library: string } | { remote: RemoteArtist } | null> {
  const key = artistKey(name);
  const lib = await api.search.suggest(name, 8);
  const hit = lib.find((s) => s.kind === "artist" && artistKey(s.label) === key);
  if (hit) return { library: hit.id };
  const res = await api.remote.search({ q: name, ...(provider ? { providers: provider } : {}), kinds: "artist", limit: 5 });
  const a = res.results.flatMap((r) => r.artists).find((x) => artistKey(x.name) === key);
  if (!a) return null;
  return a.library_artist_id ? { library: a.library_artist_id } : { remote: a };
}

/**
 * Open an artist known only by name from a remote track: the library artist if there is one,
 * else the artist's page on the track's provider, else a search for the name.
 */
export async function openArtistByName(provider: RemoteProvider | undefined, name: string, navigate: (to: string) => void): Promise<void> {
  try {
    const found = await findArtistByName(provider, name);
    if (found) return navigate("library" in found ? `/artists/${found.library}` : remoteArtistPath(found.remote));
  } catch {
    // Fall through to a search.
  }
  navigate(`/search?q=${encodeURIComponent(name)}`);
}

/** Play an artist that may not be in the library: its library songs, else its top songs online. */
export async function playNamedArtist(a: NamedArtist): Promise<void> {
  if (a.library_artist_id) return playArtist(a.library_artist_id, "now");
  try {
    let target = a.provider && a.id ? { provider: a.provider, id: a.id } : null;
    if (!target) {
      const found = await findArtistByName(a.provider, a.name);
      if (found && "library" in found) return playArtist(found.library, "now");
      if (found) target = found.remote;
    }
    if (!target) {
      toast.error(`Couldn't find ${a.name} online`);
      return;
    }
    const tracks = (await api.remote.artist(target.provider, target.id)).top_tracks;
    if (tracks.length === 0) toast.error(`No songs by ${a.name} to play`);
    else playRemote(tracks, "now");
  } catch (e) {
    toast.error(`Could not play ${a.name}: ${errorMessage(e)}`);
  }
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

/**
 * A remote track's album: its page when the source names one, else found by name (SoundCloud
 * and some others give only the title). Nothing without an album.
 */
export function RemoteAlbumLink({ t, className, onNavigate }: { t: RemoteTrack; className?: string; onNavigate?: () => void }) {
  const navigate = useNavigate();
  if (!t.album) return null;
  const cls = cn("hover:text-white hover:underline", className);
  if (t.album_id)
    return (
      <Link to={remoteAlbumPath({ provider: t.provider, id: t.album_id })} dir="auto" className={cls} onClick={onNavigate}>
        {t.album}
      </Link>
    );
  return (
    <button
      type="button"
      dir="auto"
      className={cn("truncate text-left", cls)}
      onClick={(e) => {
        e.stopPropagation();
        onNavigate?.();
        void openAlbumByName(t.artist, t.album!, navigate);
      }}
    >
      {t.album}
    </button>
  );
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
  showAlbum = true,
  extra,
  sources,
  targetAlbumId,
  recommended = false,
  digits = 2,
}: {
  t: RemoteTrack;
  index?: number;
  /** Widest number in the list, in digits (the number column is that wide). */
  digits?: number;
  /** Sibling tracks so "play" queues the rest. */
  list?: RemoteTrack[];
  showCover?: boolean;
  /** The album column (off where every row is from the same album). */
  showAlbum?: boolean;
  extra?: React.ReactNode;
  /** Every source of this track (including `t`): shown as one badge per provider, `t`'s highlighted. */
  sources?: RemoteTrack[];
  targetAlbumId?: string;
  /** A recommendation: the menu offers "Don't recommend this again". */
  recommended?: boolean;
}) {
  const menus = useMenus();
  const download = () => void acquire(t.provider, "track", t.id, t.title, targetAlbumId);
  // Owned through any of its sources, not just the one shown.
  const owned = t.library_track_id ?? sources?.find((s) => s.library_track_id)?.library_track_id ?? null;
  const play = () => {
    // The list holds one playable source per song, not necessarily the one shown here: find
    // this song in it by any of its sources, and start the queue there.
    const playable = list?.filter((x) => x.streamable) ?? [];
    const start = playable.findIndex((x) => x === t || sources?.includes(x));
    if (start >= 0) playRemote(playable, "now", start);
    else playRemote([t], "now");
  };
  return (
    <div
      className={cn("group flex h-[60px] items-center gap-3 rounded-md px-1 text-[15px] select-none sm:pl-0 hover:bg-white/6 active:bg-white/8 sm:h-[52px] sm:text-sm")}
      onContextMenu={(e) => menus.remote(e, [owned ? { ...t, library_track_id: owned } : t], owned ? undefined : download, undefined, recommended ? notInterestedSongItems(t.artist, t.title) : undefined)}
      onDoubleClick={(e) => !fromInteractive(e) && play()}
      data-touch-row
      onClick={(e) => isCoarsePointer() && !fromInteractive(e) && play()}
    >
      {/* Like the library's rows: a number that turns into play on hover, then the cover. */}
      {index !== undefined && (
        <span style={{ width: `max(1rem, ${digits}ch)` }} className="hidden shrink-0 items-center justify-end text-muted tabular-nums sm:flex">
          <span className="group-hover:hidden">{showCover ? index + 1 : (t.track_number ?? index + 1)}</span>
          <button type="button" aria-label={`Play ${t.title}`} onClick={play} className="hidden text-white group-hover:block hover:text-accent">
            <Play className="size-4 fill-current" />
          </button>
        </span>
      )}
      {showCover && (
        <div className="relative shrink-0">
          <Cover url={t.artwork_url} alt={t.title} seed={t.id} size={128} className="size-11 sm:size-9" rounded="rounded" />
          {index === undefined && (
            <button
              type="button"
              aria-label={`Play ${t.title}`}
              onClick={play}
              className="absolute inset-0 hidden items-center justify-center rounded bg-black/50 opacity-0 group-hover:opacity-100 sm:flex"
            >
              <Play className="size-4 fill-white" />
            </button>
          )}
        </div>
      )}
      {/* Laid out like the library's song rows (TrackList): badges by the title, album in a column. */}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span dir="auto" className="truncate font-medium">
            {t.title}
          </span>
          <SourceBadges active={t} sources={sources} />
        </div>
        <div className="truncate text-[13px] text-muted sm:text-xs">
          <RemoteArtistLinks t={t} />
        </div>
      </div>
      {showAlbum && (
        <div className="hidden w-[28%] min-w-0 truncate text-muted md:block">
          <RemoteAlbumLink t={t} />
        </div>
      )}
      {extra}
      {/* Where library rows have the heart: in the library (a link to it), or download. */}
      {owned ? (
        <Link
          to={`/tracks/${owned}`}
          title="In your library"
          aria-label="In your library"
          className="flex size-7 shrink-0 items-center justify-center rounded text-emerald-400 hover:text-emerald-300 max-sm:hidden"
        >
          <Check className="size-4" />
        </Link>
      ) : (
        <IconButton size="sm" label="Download to library" onClick={download} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 max-sm:hidden [@media(pointer:coarse)]:opacity-100">
          <Download className="size-4" />
        </IconButton>
      )}
      <span className="hidden w-12 shrink-0 text-right text-xs text-muted tabular-nums sm:block">{formatDuration(t.duration_ms)}</span>
      <IconButton
        size="sm"
        label="More actions"
        onClick={(e) => menus.remote(e, [owned ? { ...t, library_track_id: owned } : t], owned ? undefined : download, undefined, recommended ? notInterestedSongItems(t.artist, t.title) : undefined)}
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
  // Same look as the library's source badges (ProviderBadges): every source alike, none on phones.
  return (
    <span className="hidden gap-1 sm:inline-flex">
      {list.map((s) => (
        <a
          key={s.provider}
          href={s.url}
          target="_blank"
          rel="noreferrer noopener"
          title={s === active ? `Plays from ${providerLabel(s.provider)}` : `Also on ${providerLabel(s.provider)}`}
          className="inline-flex rounded hover:brightness-125"
        >
          <ProviderBadge provider={s.provider} />
        </a>
      ))}
    </span>
  );
}

/** A remote album's tracks that can be streamed (fetched: search results carry none). */
async function remoteAlbumTracks(a: Pick<RemoteAlbum, "provider" | "id">): Promise<RemoteTrack[]> {
  return (await api.remote.album(a.provider, a.id)).tracks.filter((t) => t.streamable);
}

/** Green check beside a title: this is in the library (links there when `to` is given). */
export function InLibraryCheck({ to }: { to?: string }) {
  const icon = <Check className="size-3.5" />;
  return to ? (
    <Link to={to} title="In your library" aria-label="In your library" className="shrink-0 text-emerald-400 hover:text-emerald-300">
      {icon}
    </Link>
  ) : (
    <span title="In your library" aria-label="In your library" className="shrink-0 text-emerald-400">
      {icon}
    </span>
  );
}

export function RemoteAlbumCard({ a, subtitle, sources }: { a: RemoteAlbum; subtitle?: React.ReactNode; /** The same album on other providers: one badge each. */ sources?: RemoteAlbum[] }) {
  const providers = [...new Set([a.provider, ...(sources ?? []).map((x) => x.provider)])].sort((x, y) => PROVIDER_RANK[x] - PROVIDER_RANK[y]);
  const owned = a.library_album_id ?? sources?.find((x) => x.library_album_id)?.library_album_id ?? null;
  const navigate = useNavigate();
  const menus = useMenus();
  return (
    <div className="group relative w-full min-w-0" onContextMenu={(e) => menus.remoteAlbum(e, a)}>
      <div className="relative">
        <Link to={remoteAlbumPath(a)} className="block">
          <div className="relative overflow-hidden rounded-lg shadow-lg shadow-black/30">
            <Cover url={a.artwork_url} alt={a.title} seed={a.id} className="w-full transition group-hover:brightness-75" />
            <span className="absolute top-1.5 left-1.5 flex gap-1">
              {providers.map((p) => (
                <ProviderBadge key={p} provider={p} />
              ))}
            </span>
          </div>
        </Link>
        <CardPlayButton label={`Play ${a.title}`} onPlay={async () => playRemote(await remoteAlbumTracks(a), "now")} />
      </div>
      <div className="mt-2 flex min-w-0 items-start gap-1">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1">
            <Link to={remoteAlbumPath(a)} dir="auto" className="block truncate text-sm font-semibold hover:underline">
              {a.title}
            </Link>
            {owned && <InLibraryCheck to={`/albums/${owned}`} />}
          </div>
          <div className="truncate text-xs text-muted">
            {subtitle ?? (
              <>
                {a.artist_id ? (
                  <Link to={remoteArtistPath({ provider: a.provider, id: a.artist_id })} dir="auto" className="hover:text-white hover:underline">
                    {a.artist}
                  </Link>
                ) : (
                  <button
                    type="button"
                    dir="auto"
                    onClick={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      void openArtistByName(a.provider, a.artist, navigate);
                    }}
                    className="hover:text-white hover:underline"
                  >
                    {a.artist}
                  </button>
                )}
                {a.year ? ` · ${a.year}` : ""}
                {a.track_count ? ` · ${plural(a.track_count, "song")}` : ""}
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

/**
 * An artist that may not be in the library: online, or known only by name (recommendations,
 * similar artists). Opens its library page, its page online, or finds it by name.
 */
export function OnlineArtistCard({
  a,
  image,
  subtitle,
  recommended = false,
  children,
}: {
  a: NamedArtist;
  image?: string | null;
  subtitle?: React.ReactNode;
  /** A recommendation: the menu offers "Don't recommend this artist again". */
  recommended?: boolean;
  children?: React.ReactNode;
}) {
  const menus = useMenus();
  const navigate = useNavigate();
  const to = a.library_artist_id
    ? `/artists/${a.library_artist_id}`
    : a.provider && a.id
      ? remoteArtistPath({ provider: a.provider, id: a.id })
      : `/search?tab=remote&q=${encodeURIComponent(a.name)}`;
  const byName = !a.library_artist_id && !(a.provider && a.id);
  const onClick = (e: React.MouseEvent) => {
    if (!byName || e.ctrlKey || e.metaKey || e.shiftKey || e.button !== 0) return;
    e.preventDefault();
    void openArtistByName(a.provider, a.name, navigate);
  };
  const menu = (e: React.MouseEvent) => menus.remoteArtist(e, a, { recommended });
  return (
    <div className="group relative w-full min-w-0 text-center" onContextMenu={menu}>
      <div className="relative">
        <Link to={to} onClick={onClick} className="block rounded-full">
          <ArtistImage url={image} name={a.name} className="w-full shadow-lg shadow-black/30 transition group-hover:brightness-75" />
        </Link>
        <CardPlayButton label={`Play ${a.name}`} onPlay={() => playNamedArtist(a)} />
      </div>
      <button
        type="button"
        aria-label={`More actions for ${a.name}`}
        title="More actions"
        onClick={menu}
        className="absolute top-1 right-1 rounded-full bg-black/60 p-1 text-white/80 opacity-0 transition group-hover:opacity-100 hover:bg-black/80 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
      >
        <MoreHorizontal className="size-4" />
      </button>
      <div className="mt-2 flex items-center justify-center gap-1">
        <Link to={to} onClick={onClick} dir="auto" className="block truncate text-sm font-semibold hover:underline">
          {a.name}
        </Link>
        {a.library_artist_id && <InLibraryCheck />}
      </div>
      {subtitle && <div className="truncate text-xs text-muted">{subtitle}</div>}
      {children}
    </div>
  );
}

export function RemoteArtistCard({ a }: { a: RemoteArtist }) {
  return (
    <OnlineArtistCard
      a={{ name: a.name, provider: a.provider, id: a.id, url: a.url, library_artist_id: a.library_artist_id }}
      image={a.image_url}
      subtitle={
        <span className="inline-flex items-center gap-1.5">
          <ProviderBadge provider={a.provider} />
          {a.followers ? `${Intl.NumberFormat(undefined, { notation: "compact" }).format(a.followers)} followers` : null}
        </span>
      }
    />
  );
}

export function SourceLink({ url, className }: { url: string; className?: string }) {
  return (
    <a href={url} target="_blank" rel="noreferrer noopener" className={cn("inline-flex items-center gap-1 text-xs text-muted hover:text-white", className)}>
      Open <ExternalLink className="size-3" />
    </a>
  );
}
