import { Fragment } from "react";
import { Link } from "react-router";
import type { ArtistRef } from "@/api/types";
import { cn } from "@/lib/utils";

/**
 * "Artist A, Artist B" with every library artist linked. Falls back to the plain credit string
 * when there are no structured artists (e.g. remote tracks).
 */
export function ArtistLinks({
  artists,
  fallback,
  className,
  linkClassName = "hover:text-white hover:underline",
  onNavigate,
}: {
  artists: ArtistRef[] | undefined | null;
  fallback?: string | null;
  className?: string;
  linkClassName?: string;
  /** Called when a link is followed (e.g. close an overlay). */
  onNavigate?: () => void;
}) {
  if (!artists?.length) return fallback ? <span dir="auto" className={className}>{fallback}</span> : null;
  return (
    <span className={className}>
      {artists.map((a, i) => (
        <Fragment key={`${a.id ?? a.name}-${i}`}>
          {i > 0 && ", "}
          {a.id ? (
            <Link
              to={`/artists/${a.id}`}
              dir="auto"
              className={cn(linkClassName)}
              onClick={(e) => {
                e.stopPropagation();
                onNavigate?.();
              }}
              onDoubleClick={(e) => e.stopPropagation()}
            >
              {a.name}
            </Link>
          ) : (
            <span dir="auto">{a.name}</span>
          )}
        </Fragment>
      ))}
    </span>
  );
}
