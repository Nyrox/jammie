import { Link } from "react-router";
import { MoreHorizontal, Play } from "lucide-react";
import type { AlbumSummary, ArtistSummary } from "@/api/types";
import { albumTypeLabel, plural } from "@/lib/format";
import { playAlbum, playArtist } from "@/lib/playback";
import { ArtistImage, Cover } from "@/components/ui/Misc";
import { useMenus } from "@/components/menus/menus";
import { QualityBadge, ProviderBadges } from "./Badges";
import { useDownloads } from "@/stores/downloads";
import { CloudCheck } from "./Icons";
import { ArtistLinks } from "./ArtistLinks";

export function AlbumCard({ album, subtitle }: { album: AlbumSummary; subtitle?: React.ReactNode }) {
  const menus = useMenus();
  const pinned = useDownloads((s) => s.pins.some((p) => p.entity_type === "album" && p.entity_id === album.id));
  return (
    <div className="group relative w-full min-w-0" onContextMenu={(e) => menus.album(e, album)}>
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
      <button
        type="button"
        aria-label={`Play ${album.title}`}
        onClick={() => void playAlbum(album.id)}
        className="absolute right-2 bottom-[calc(theme(spacing.12)+0.5rem)] flex size-11 translate-y-2 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-xl transition group-hover:translate-y-0 group-hover:opacity-100 focus-visible:translate-y-0 focus-visible:opacity-100"
      >
        <Play className="ml-0.5 size-5 fill-current" />
      </button>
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
      <Link to={`/artists/${artist.id}`} className="block rounded-full">
        <ArtistImage hash={artist.image} name={artist.name} className="w-full shadow-lg shadow-black/30 transition group-hover:brightness-75" />
      </Link>
      <button
        type="button"
        aria-label={`Play ${artist.name}`}
        onClick={() => void playArtist(artist.id)}
        className="absolute right-1 bottom-12 flex size-10 items-center justify-center rounded-full bg-accent text-accent-fg opacity-0 shadow-xl transition group-hover:opacity-100 focus-visible:opacity-100"
      >
        <Play className="ml-0.5 size-4 fill-current" />
      </button>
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
        {subtitle ?? `${plural(artist.album_count, "album")} · ${plural(artist.track_count, "track")}`}
      </div>
    </div>
  );
}

export function CardGrid({ children, size = "md" }: { children: React.ReactNode; size?: "sm" | "md" }) {
  return (
    <div
      className={
        size === "sm"
          ? "grid grid-cols-[repeat(auto-fill,minmax(130px,1fr))] gap-4"
          : "grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-x-4 gap-y-6"
      }
    >
      {children}
    </div>
  );
}
