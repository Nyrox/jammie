import { Link } from "react-router";
import { Play, Radio } from "lucide-react";
import type { MixSummary, RecentContext } from "@/api/types";
import { startRadio, playAlbum, playArtist, playPlaylist } from "@/lib/playback";
import { artUrl } from "@/api/urls";
import { hashColor } from "@/lib/color";
import { relativeTime } from "@/lib/format";
import { usePlayer } from "@/stores/player";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { useMenus } from "@/components/menus/menus";

/** Four-cover mosaic (playlists, mixes). */
export function Mosaic({ covers, alt, seed, className }: { covers: string[]; alt: string; seed: string; className?: string }) {
  if (covers.length >= 4)
    return (
      <div className={`grid aspect-square grid-cols-2 overflow-hidden rounded-lg ${className ?? ""}`} role="img" aria-label={alt}>
        {covers.slice(0, 4).map((c, i) => (
          <img key={i} src={artUrl(c, 128) ?? undefined} alt="" loading="lazy" className="size-full object-cover" />
        ))}
      </div>
    );
  return <Cover hash={covers[0]} alt={alt} seed={seed} className={className} />;
}

export function MixCard({ mix }: { mix: MixSummary }) {
  const color = mix.color ?? hashColor(mix.id);
  return (
    <button
      type="button"
      onClick={() => void startRadio(mix.request.seeds, mix.request, mix.title)}
      className="group w-full min-w-0 text-left"
      aria-label={`Play ${mix.title}`}
    >
      <div className="relative overflow-hidden rounded-lg shadow-lg shadow-black/30" style={{ background: color }}>
        <Mosaic covers={mix.covers} alt="" seed={mix.id} className="w-full opacity-80 mix-blend-luminosity transition group-hover:opacity-60" />
        <div className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/10 to-transparent" />
        <div className="absolute right-3 bottom-3 left-3">
          <div dir="auto" className="line-clamp-2 text-lg leading-tight font-extrabold">
            {mix.title}
          </div>
        </div>
        <span className="absolute top-2 right-2 flex size-10 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-xl transition group-hover:opacity-100 group-focus-visible:opacity-100">
          <Play className="ml-0.5 size-4 fill-current" />
        </span>
        <Radio className="absolute top-2 left-2 size-4 text-white/80" />
      </div>
      <div dir="auto" className="mt-2 line-clamp-2 text-xs text-muted">
        {mix.subtitle}
      </div>
    </button>
  );
}

function recentTarget(r: RecentContext): { to: string | null; title: string; sub: string; cover: string | null; round?: boolean } {
  switch (r.kind) {
    case "album":
      return { to: r.album ? `/albums/${r.album.id}` : null, title: r.album?.title ?? r.label ?? "Album", sub: r.album?.artist_credit ?? "", cover: r.album?.cover ?? null };
    case "playlist":
      return { to: r.playlist ? `/playlists/${r.playlist.id}` : null, title: r.playlist?.name ?? r.label ?? "Playlist", sub: "Playlist", cover: r.playlist?.cover ?? r.playlist?.covers[0] ?? null };
    case "artist":
      return { to: r.artist ? `/artists/${r.artist.id}` : null, title: r.artist?.name ?? r.label ?? "Artist", sub: "Artist", cover: r.artist?.image ?? null, round: true };
    case "track":
      return { to: r.track ? `/albums/${r.track.album_id}` : null, title: r.track?.title ?? r.label ?? "Track", sub: r.track?.artist_credit ?? "", cover: r.track?.cover ?? null };
    default:
      return { to: null, title: r.label ?? "Radio", sub: "Radio", cover: r.track?.cover ?? r.album?.cover ?? null };
  }
}

function playRecent(r: RecentContext) {
  if (r.kind === "album" && r.album) void playAlbum(r.album.id);
  else if (r.kind === "playlist" && r.playlist) void playPlaylist(r.playlist.id);
  else if (r.kind === "artist" && r.artist) void playArtist(r.artist.id);
  else if (r.kind === "track" && r.track) usePlayer.getState().playTracks([r.track], 0, null);
  else if (r.kind === "radio" && r.id) {
    const seeds = r.id
      .split(",")
      .map((s) => s.split(":"))
      .filter((p) => p.length === 2)
      .map(([kind, id]) => ({ kind: kind as "artist", id }));
    if (seeds.length) void startRadio(seeds, {}, r.label ?? undefined);
  }
}

/** Compact "jump back in" tile. */
export function RecentTile({ r }: { r: RecentContext }) {
  const t = recentTarget(r);
  const menus = useMenus();
  const onMenu = (e: React.MouseEvent) => {
    if (r.kind === "album" && r.album) menus.album(e, r.album);
    else if (r.kind === "artist" && r.artist) menus.artist(e, r.artist);
    else if (r.kind === "playlist" && r.playlist) menus.playlist(e, r.playlist);
    else if (r.kind === "track" && r.track) menus.track(e, [r.track]);
  };
  const body = (
    <>
      {t.round ? (
        <ArtistImage hash={t.cover} name={t.title} size={128} className="size-14 shrink-0 rounded-none" />
      ) : (
        <Cover hash={t.cover} alt={t.title} size={128} className="size-14 shrink-0" rounded="rounded-l-lg" />
      )}
      <div className="min-w-0 flex-1 pr-10">
        <div dir="auto" className="truncate text-sm font-semibold">
          {t.title}
        </div>
        <div className="truncate text-xs text-muted">
          <span dir="auto">{t.sub}</span> · {relativeTime(r.played_at)}
        </div>
      </div>
    </>
  );
  return (
    <div className="group relative flex items-center gap-3 overflow-hidden rounded-lg bg-white/6 transition hover:bg-white/12" onContextMenu={onMenu}>
      {t.to ? (
        <Link to={t.to} className="flex min-w-0 flex-1 items-center gap-3">
          {body}
        </Link>
      ) : (
        <div className="flex min-w-0 flex-1 items-center gap-3">{body}</div>
      )}
      <button
        type="button"
        aria-label={`Play ${t.title}`}
        onClick={() => playRecent(r)}
        className="absolute right-2 flex size-9 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-lg transition group-hover:opacity-100 focus-visible:opacity-100"
      >
        <Play className="ml-0.5 size-4 fill-current" />
      </button>
    </div>
  );
}
