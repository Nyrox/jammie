export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) return "–:––";
  const s = Math.floor(ms / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}` : `${m}:${String(sec).padStart(2, "0")}`;
}

/** "1 h 23 min" / "42 min" */
export function formatLongDuration(ms: number): string {
  const totalMin = Math.round(ms / 60000);
  const h = Math.floor(totalMin / 60);
  const m = totalMin % 60;
  if (h >= 24) {
    const d = Math.floor(h / 24);
    return `${d} d ${h % 24} h`;
  }
  return h > 0 ? `${h} h ${m} min` : `${m} min`;
}

export function formatBytes(n: number | null | undefined): string {
  if (!n || n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(units.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
  const v = n / 1024 ** i;
  return `${v >= 100 || i === 0 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

export function formatBitrate(bps: number | null | undefined): string | null {
  if (!bps) return null;
  return `${Math.round(bps / 1000)} kbps`;
}

export function formatSampleRate(hz: number | null | undefined): string | null {
  if (!hz) return null;
  return `${(hz / 1000).toFixed(hz % 1000 === 0 ? 0 : 1)} kHz`;
}

const rtf = typeof Intl !== "undefined" ? new Intl.RelativeTimeFormat(undefined, { numeric: "auto" }) : null;

export function relativeTime(ms: number | null | undefined, now = Date.now()): string {
  if (!ms) return "never";
  const diff = (ms - now) / 1000;
  const abs = Math.abs(diff);
  const table: [number, Intl.RelativeTimeFormatUnit][] = [
    [60, "second"],
    [3600, "minute"],
    [86400, "hour"],
    [604800, "day"],
    [2629800, "week"],
    [31557600, "month"],
    [Infinity, "year"],
  ];
  const divisors: Record<string, number> = {
    second: 1,
    minute: 60,
    hour: 3600,
    day: 86400,
    week: 604800,
    month: 2629800,
    year: 31557600,
  };
  for (const [limit, unit] of table) {
    if (abs < limit) {
      const v = Math.round(diff / divisors[unit]);
      return rtf ? rtf.format(v, unit) : `${v} ${unit}s`;
    }
  }
  return new Date(ms).toLocaleDateString();
}

export function formatDate(ms: number | null | undefined): string {
  if (!ms) return "—";
  return new Date(ms).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

export function formatDateTime(ms: number | null | undefined): string {
  if (!ms) return "—";
  return new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}

export function albumTypeLabel(t: string): string {
  const map: Record<string, string> = {
    album: "Album",
    ep: "EP",
    single: "Single",
    compilation: "Compilation",
    live: "Live",
    soundtrack: "Soundtrack",
    remix: "Remix",
    mixtape: "Mixtape",
    broadcast: "Broadcast",
    other: "Other",
  };
  return map[t] ?? t;
}

export function providerLabel(p: string): string {
  const map: Record<string, string> = {
    file: "Library",
    upload: "Upload",
    folder: "Folder",
    jellyfin: "Jellyfin",
    youtube: "YouTube",
    soundcloud: "SoundCloud",
    bandcamp: "Bandcamp",
    spotify: "Spotify",
    musicbrainz: "MusicBrainz",
    discogs: "Discogs",
    rym: "RateYourMusic",
    lastfm: "Last.fm",
    deezer: "Deezer",
    wikidata: "Wikidata",
    wikipedia: "Wikipedia",
    homepage: "Homepage",
  };
  return map[p] ?? p.charAt(0).toUpperCase() + p.slice(1);
}

/** Rating 0..10 → "4.5". */
export function ratingLabel(r: number | null | undefined): string {
  if (r === null || r === undefined) return "Unrated";
  return (r / 2).toFixed(r % 2 ? 1 : 0);
}
