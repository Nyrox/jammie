// Audio fixtures generated with ffmpeg: short sine tones with real tags (non-English text,
// "feat." credits, multi-disc, embedded cover art, several formats, a compilation).
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

export type Format = "flac" | "mp3" | "opus" | "ogg" | "m4a";

export interface FixtureTrack {
  title: string;
  artist: string;
  track: number;
  disc?: number;
  /** Seconds (default 8). */
  seconds?: number;
}

export interface FixtureAlbum {
  /** Stable key used by tests. */
  key: string;
  album: string;
  albumArtist: string;
  year: number;
  genre: string;
  format: Format;
  /** Cover color (embedded when the container supports it, else written as cover.jpg). */
  cover?: string;
  compilation?: boolean;
  discs?: number;
  tracks: FixtureTrack[];
}

/** Main library: seeded into the shared server and reused by the import specs. */
export const LIBRARY: FixtureAlbum[] = [
  {
    key: "yoake",
    album: "夜明けのうた",
    albumArtist: "宇多田ヒカリ",
    year: 2019,
    genre: "J-Pop",
    format: "flac",
    cover: "0xd94f70",
    discs: 2,
    tracks: [
      { disc: 1, track: 1, title: "はじまり", artist: "宇多田ヒカリ" },
      { disc: 1, track: 2, title: "桜吹雪 (feat. Björk Guðmundsdóttir)", artist: "宇多田ヒカリ" },
      { disc: 2, track: 1, title: "夜明け", artist: "宇多田ヒカリ" },
      { disc: 2, track: 2, title: "おわり", artist: "宇多田ヒカリ" },
    ],
  },
  {
    key: "kino",
    album: "Группа крови",
    albumArtist: "Кино Звёзды",
    year: 1988,
    genre: "Post-Punk",
    format: "mp3",
    cover: "0x3b6fd9",
    tracks: [
      { track: 1, title: "Звезда по имени Солнце", artist: "Кино Звёзды" },
      { track: 2, title: "Кукушка", artist: "Кино Звёзды feat. Земфира" },
      { track: 3, title: "Пачка сигарет", artist: "Кино Звёзды" },
    ],
  },
  {
    key: "cafe",
    album: "Café Ümlaut",
    albumArtist: "Céline Dröme",
    year: 2021,
    genre: "Chanson",
    format: "opus",
    cover: "0x2fa36b",
    tracks: [
      { track: 1, title: "Été Indien", artist: "Céline Dröme" },
      { track: 2, title: "Naïve Señorita", artist: "Céline Dröme" },
      { track: 3, title: "Œuvre Noire", artist: "Céline Dröme" },
    ],
  },
  {
    key: "souffle",
    album: "Second Souffle",
    albumArtist: "Céline Dröme",
    year: 2023,
    genre: "Chanson",
    format: "ogg",
    tracks: [
      { track: 1, title: "Renaissance", artist: "Céline Dröme" },
      { track: 2, title: "Brûlure", artist: "Céline Dröme" },
    ],
  },
  {
    key: "hits",
    album: "Ünïcode Hits Vol. 1",
    albumArtist: "Various Artists",
    year: 2022,
    genre: "Pop",
    format: "m4a",
    cover: "0xe0b030",
    compilation: true,
    tracks: [
      { track: 1, title: "Ånglamark", artist: "Zebra Ångström" },
      { track: 2, title: "Mélodie", artist: "Céline Dröme" },
      { track: 3, title: "Северный ветер", artist: "Кино Звёзды" },
      { track: 4, title: "風の詩", artist: "宇多田ヒカリ" },
    ],
  },
  {
    key: "nordlys",
    album: "Nordlys",
    albumArtist: "Ábel Ørsted",
    year: 2015,
    genre: "Ambient",
    format: "mp3",
    tracks: [
      { track: 1, title: "Aurora", artist: "Ábel Ørsted" },
      { track: 2, title: "Fjord", artist: "Ábel Ørsted" },
      { track: 3, title: "Midnattssol", artist: "Ábel Ørsted" },
    ],
  },
];

/** Album used only by the folder-import spec. */
export const FOLDER_ALBUM: FixtureAlbum = {
  key: "folder",
  album: "Øresund Nächte",
  albumArtist: "Mädchen Ölund",
  year: 2010,
  genre: "Electronic",
  format: "flac",
  cover: "0x8040c0",
  tracks: [
    { track: 1, title: "Brücke", artist: "Mädchen Ölund" },
    { track: 2, title: "Ström (feat. Søren Kierkegård)", artist: "Mädchen Ölund" },
  ],
};

export function ext(f: Format): string {
  return f;
}

/** Relative path of a track file inside an album directory. */
export function trackFile(a: FixtureAlbum, t: FixtureTrack): string {
  const n = String(t.track).padStart(2, "0");
  const d = a.discs && a.discs > 1 ? `${t.disc ?? 1}-` : "";
  return `${d}${n} ${asciiName(t.title)}.${ext(a.format)}`;
}

/** Album directory name (ASCII so it is portable across file systems and shells). */
export function albumDir(a: FixtureAlbum): string {
  return `${asciiName(a.albumArtist)} - ${asciiName(a.album)}`;
}

function asciiName(s: string): string {
  const out = s
    .normalize("NFKD")
    .replace(/[^\x20-\x7e]/g, "")
    .replace(/[\\/:*?"<>|()]/g, "")
    .replace(/\s+/g, " ")
    .trim();
  // Non-Latin titles become a stable hash-like name.
  return out.length >= 2 ? out : `t${Buffer.from(s).toString("hex").slice(0, 10)}`;
}

let freq = 220;
function nextFreq(): number {
  freq += 37;
  return freq;
}

function run(args: string[]): void {
  const r = spawnSync(process.env.JAMMIE_E2E_FFMPEG ?? "ffmpeg", ["-hide_banner", "-loglevel", "error", "-y", ...args], {
    encoding: "utf8",
    windowsHide: true,
  });
  if (r.status !== 0) throw new Error(`ffmpeg failed (${r.status}): ffmpeg ${args.join(" ")}\n${r.stderr}${r.error ?? ""}`);
}

function makeCover(file: string, color: string): void {
  run(["-f", "lavfi", "-i", `color=c=${color}:s=320x320`, "-frames:v", "1", "-q:v", "4", file]);
}

const CODEC: Record<Format, string[]> = {
  flac: ["-c:a", "flac"],
  mp3: ["-c:a", "libmp3lame", "-b:a", "96k", "-id3v2_version", "3"],
  opus: ["-c:a", "libopus", "-b:a", "48k"],
  ogg: ["-c:a", "libvorbis", "-q:a", "2"],
  m4a: ["-c:a", "aac", "-b:a", "96k"],
};

/** Containers ffmpeg can embed a cover into. */
const EMBEDS_COVER: Record<Format, boolean> = { flac: true, mp3: true, m4a: true, opus: false, ogg: false };

export function writeAlbum(root: string, a: FixtureAlbum): string {
  const dir = path.join(root, albumDir(a));
  fs.mkdirSync(dir, { recursive: true });
  let cover: string | null = null;
  if (a.cover) {
    cover = path.join(dir, "cover.jpg");
    makeCover(cover, a.cover);
  }
  for (const t of a.tracks) {
    const out = path.join(dir, trackFile(a, t));
    const seconds = t.seconds ?? 8;
    const args = ["-f", "lavfi", "-i", `sine=frequency=${nextFreq()}:duration=${seconds}:sample_rate=44100`];
    const embed = cover && EMBEDS_COVER[a.format];
    if (embed) args.push("-i", cover!);
    args.push("-map", "0:a");
    if (embed) args.push("-map", "1:v", "-c:v", "mjpeg", "-disposition:v", "attached_pic");
    args.push("-ac", "1", ...CODEC[a.format]);
    const meta: Record<string, string> = {
      title: t.title,
      artist: t.artist,
      album: a.album,
      album_artist: a.albumArtist,
      track: `${t.track}/${a.tracks.filter((x) => (x.disc ?? 1) === (t.disc ?? 1)).length}`,
      date: String(a.year),
      genre: a.genre,
    };
    if (a.discs && a.discs > 1) meta.disc = `${t.disc ?? 1}/${a.discs}`;
    if (a.compilation) meta.compilation = "1";
    for (const [k, v] of Object.entries(meta)) args.push("-metadata", `${k}=${v}`);
    args.push(out);
    run(args);
  }
  // Keep cover.jpg only where it could not be embedded (folder art), so embedded art is what's tested.
  if (cover && EMBEDS_COVER[a.format]) fs.rmSync(cover);
  return dir;
}

export interface Fixtures {
  root: string;
  /** `<root>/library/<album dir>/...` */
  library: string;
  /** `<root>/folder-root/<album dir>/...` (JAMMIE_IMPORT_ROOTS of the folder spec) */
  folderRoot: string;
}

export function generateFixtures(root: string): Fixtures {
  const library = path.join(root, "library");
  const folderRoot = path.join(root, "folder-root");
  for (const a of LIBRARY) writeAlbum(library, a);
  writeAlbum(folderRoot, FOLDER_ALBUM);
  return { root, library, folderRoot };
}

export function fixturePaths(root: string): Fixtures {
  return { root, library: path.join(root, "library"), folderRoot: path.join(root, "folder-root") };
}

/** All files of an album directory with their path relative to `base` (upload keeps relative paths). */
export function albumFiles(base: string, a: FixtureAlbum): { abs: string; rel: string }[] {
  const dir = path.join(base, albumDir(a));
  return fs
    .readdirSync(dir)
    .sort()
    .map((f) => ({ abs: path.join(dir, f), rel: `${albumDir(a)}/${f}` }));
}

export function allTracks(albums = LIBRARY): (FixtureTrack & { album: FixtureAlbum })[] {
  return albums.flatMap((a) => a.tracks.map((t) => ({ ...t, album: a })));
}
