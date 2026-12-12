import type { RemoteProvider, StreamQuality } from "./types";
import { API_BASE, toQueryString } from "./client";

export type ArtSize = 64 | 128 | 256 | 512 | 1024;

/** URL for a stored image (cover / artist image) by content hash. */
export function artUrl(hash: string | null | undefined, size: ArtSize = 256): string | null {
  if (!hash) return null;
  return `${API_BASE}/media/art/${encodeURIComponent(hash)}?size=${size}`;
}

/** Proxied external artwork (avoids mixed content / hotlink issues). */
export function remoteArtUrl(url: string | null | undefined): string | null {
  if (!url) return null;
  if (url.startsWith("/")) return url;
  return `${API_BASE}/media/remote-art${toQueryString({ url })}`;
}

export function streamUrl(trackId: string, quality: StreamQuality, codecs: string[], source?: string): string {
  return `${API_BASE}/media/tracks/${encodeURIComponent(trackId)}/stream${toQueryString({
    quality,
    codecs: codecs.join(","),
    source,
  })}`;
}

export function downloadUrl(trackId: string, quality: StreamQuality): string {
  return `${API_BASE}/media/tracks/${encodeURIComponent(trackId)}/download${toQueryString({ quality })}`;
}

export function remoteStreamUrl(provider: RemoteProvider, id: string): string {
  return `${API_BASE}/media/remote/${provider}/${encodeURIComponent(id)}/stream`;
}

export function albumZipUrl(albumId: string): string {
  return `${API_BASE}/albums/${encodeURIComponent(albumId)}/download.zip`;
}

export function wsUrl(): string {
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${location.host}${API_BASE}/ws`;
}
