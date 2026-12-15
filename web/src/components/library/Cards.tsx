import { Link } from "react-router";
import { MoreHorizontal } from "lucide-react";
import type { AlbumSummary, ArtistSummary } from "@/api/types";
import { albumTypeLabel, plural } from "@/lib/format";
import { playAlbum, playArtist } from "@/lib/playback";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { useMenus } from "@/components/menus/menus";
import { QualityBadge, ProviderBadges } from "./Badges";
import { useDownloads } from "@/stores/downloads";
import { CloudCheck } from "./Icons";
import { ArtistLinks } from "./ArtistLinks";
import { CardPlayButton } from "./CardPlayButton";

export function AlbumCard({ album, subtitle }: { album: AlbumSummary; subtitle?: React.ReactNode }) {
  const menus = useMenus();
  const pinned = useDownloads((s) => s.pins.some((p) => p.entity_type === "album" && p.entity_id === album.id));
  return (
    <div className="group relative w-full min-w-0" onContextMenu={(e) => menus.album(e, album)}>
      <div className="relative">
        <Link to={`/albums/${album.id}`} className="block rounded-lg focus-visible:outline-offset-4">
          <div className="relative overflow-hidden rounded-lg shadow-lg shadow-black/30">
            <Cover hash={album.cover} alt={album.title} seed={album.id} size={256} className="w-full transition group-hover:brightness-75" />
            <div className="absolute top-1.5 left-1.5 flex gap-1">
              <QualityBadge q={album.quality} compact />
              <ProviderBadges providers={album.providers} max={2} />
            </div>
            {pinned && (
              <span className="absolute top-1.5 right-1.5 rounded-full bg-black/60 p-1" title="Available offline">
                <CloudCheck className="size-3.5 text-emerald-300" />
              </span>
            )}
          </div>
        </Link>
        <CardPlayButton label={`Play ${album.title}`} onPlay={() => playAlbum(album.id)} />
      </div>
      <div className="mt-2 flex items-start gap-1">
        <div className="min-w-0 flex-1">
          <Link to={`/albums/${album.id}`} dir="auto" className="block truncate text-sm font-semibold hover:underline">
            {album.title}
          </Link>
          <div className="truncate text-xs text-muted">
            {subtitle ?? (
              <>
                <ArtistLinks artists={album.artists} fallback={album.artist_credit} />
                {album.year ? ` · ${album.year}` : ""}
                {album.album_type !== "album" ? ` · ${albumTypeLabel(album.album_type)}` : ""}
              </>
            )}
          </div>
        </div>
        <button
          type="button"
          aria-label={`More actions for ${album.title}`}
          title="More actions"
          onClick={(e) => menus.album(e, album)}
          className="mt-0.5 rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
        >
          <MoreHorizontal className="size-4" />
        </button>
      </div>
    </div>
  );
}

export function ArtistCard({ artist, subtitle }: { artist: ArtistSummary; subtitle?: React.ReactNode }) {
  const menus = useMenus();
  return (
    <div className="group relative w-full min-w-0 text-center" onContextMenu={(e) => menus.artist(e, artist)}>
      <div className="relative">
        <Link to={`/artists/${artist.id}`} className="block rounded-full">
          <ArtistImage hash={artist.image} name={artist.name} className="w-full shadow-lg shadow-black/30 transition group-hover:brightness-75" />
        </Link>
        <CardPlayButton label={`Play ${artist.name}`} onPlay={() => playArtist(artist.id)} round />
      </div>
      <button
        type="button"
        aria-label={`More actions for ${artist.name}`}
        title="More actions"
        onClick={(e) => menus.artist(e, artist)}
        className="absolute top-1 right-1 rounded-full bg-black/60 p-1 text-white/80 opacity-0 transition group-hover:opacity-100 hover:bg-black/80 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
      >
        <MoreHorizontal className="size-4" />
      </button>
      <Link to={`/artists/${artist.id}`} dir="auto" className="mt-2 block truncate text-sm font-semibold hover:underline">
        {artist.name}
      </Link>
      <div className="truncate text-xs text-muted">
        {subtitle ?? `${plural(artist.album_count, "album")} · ${plural(artist.track_count, "song")}`}
      </div>
    </div>
  );
}

export function CardGrid({ children, size = "md", rowOnPhones = false }: { children: React.ReactNode; size?: "sm" | "md"; rowOnPhones?: boolean }) {
  const grid =
    size === "sm"
      ? "grid grid-cols-[repeat(auto-fill,minmax(100px,1fr))] gap-3 sm:grid-cols-[repeat(auto-fill,minmax(130px,1fr))] sm:gap-4"
      : "grid grid-cols-[repeat(auto-fill,minmax(140px,1fr))] gap-x-3 gap-y-5 sm:grid-cols-[repeat(auto-fill,minmax(160px,1fr))] sm:gap-x-4 sm:gap-y-6";
  if (!rowOnPhones) return <div className={grid}>{children}</div>;
  // Phones: one horizontally scrolling row (like Home's shelves) instead of a tall grid.
  return (
    <div
      className={
        size === "sm"
          ? "hide-scrollbar -mx-4 flex gap-3 overflow-x-auto px-4 max-sm:[&>*]:w-28 max-sm:[&>*]:shrink-0 sm:mx-0 sm:grid sm:grid-cols-[repeat(auto-fill,minmax(130px,1fr))] sm:gap-4 sm:overflow-visible sm:px-0"
          : "hide-scrollbar -mx-4 flex gap-3 overflow-x-auto px-4 max-sm:[&>*]:w-40 max-sm:[&>*]:shrink-0 sm:mx-0 sm:grid sm:grid-cols-[repeat(auto-fill,minmax(160px,1fr))] sm:gap-x-4 sm:gap-y-6 sm:overflow-visible sm:px-0"
      }
    >
      {children}
    </div>
  );
}
