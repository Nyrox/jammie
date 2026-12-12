// A tiny Jellyfin stand-in implementing exactly what Jammie's importer calls
// (crates/jammie-server/src/ingest/jellyfin.rs):
//   POST /Users/AuthenticateByName      GET /System/Info          GET /Users  (GET /Users/Me)
//   GET  /Library/VirtualFolders        GET /Items (Audio pages, favourite albums/artists, playlists)
//   GET  /Playlists/{id}/Items          GET /Items/{id}/Download  GET /Items/{id}/Images/Primary
// Every request is recorded so specs can assert what the server asked for.
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import type { Page } from "@playwright/test";
import { albumDir, trackFile, type FixtureAlbum } from "./media";

export interface MockTrack {
  id: string;
  album: FixtureAlbum;
  index: number;
  file: string;
  playCount: number;
  lastPlayed?: string;
  favorite: boolean;
}

export interface JellyfinMock {
  url: string;
  token: string;
  user: { id: string; name: string; password: string };
  tracks: MockTrack[];
  requests: { method: string; path: string; query: Record<string, string>; authed: boolean }[];
  close(): Promise<void>;
}

const SERVER_ID = "mock-jellyfin-0001";

export async function startJellyfinMock(opts: {
  libraryDir: string;
  albums: FixtureAlbum[];
  /** title → play count / favourite overrides */
  userData?: Record<string, { playCount?: number; lastPlayed?: string; favorite?: boolean }>;
  favoriteAlbums?: string[];
  favoriteArtists?: string[];
  playlist?: { name: string; titles: string[] };
  coverFile?: string;
}): Promise<JellyfinMock> {
  const user = { id: "c0ffee00c0ffee00c0ffee00c0ffee00", name: "jelly-alice", password: "jelly-pass" };
  const token = "mock-access-token-5f3a";
  const apiKey = "mock-api-key-9b1c";
  const tracks: MockTrack[] = [];
  let n = 0;
  for (const a of opts.albums) {
    for (const t of a.tracks) {
      n++;
      const ud = opts.userData?.[t.title] ?? {};
      tracks.push({
        id: `a0d10${String(n).padStart(27, "0")}`,
        album: a,
        index: n,
        file: path.join(opts.libraryDir, albumDir(a), trackFile(a, t)),
        playCount: ud.playCount ?? 0,
        lastPlayed: ud.lastPlayed,
        favorite: ud.favorite ?? false,
      });
    }
  }
  const albumId = (a: FixtureAlbum) => `a1b0${Buffer.from(a.key).toString("hex").padEnd(28, "0").slice(0, 28)}`;
  const artistId = (name: string) => `a2b0${Buffer.from(name).toString("hex").padEnd(28, "0").slice(0, 28)}`;

  const audioItem = (t: MockTrack) => {
    const ft = t.album.tracks.find((x) => trackFile(t.album, x) === path.basename(t.file))!;
    const size = fs.statSync(t.file).size;
    const ext = path.extname(t.file).slice(1);
    return {
      Id: t.id,
      Name: ft.title,
      Type: "Audio",
      MediaType: "Audio",
      Album: t.album.album,
      AlbumId: albumId(t.album),
      AlbumArtist: t.album.albumArtist,
      AlbumArtists: [{ Name: t.album.albumArtist, Id: artistId(t.album.albumArtist) }],
      Artists: [ft.artist],
      ArtistItems: [{ Name: ft.artist, Id: artistId(ft.artist) }],
      IndexNumber: ft.track,
      ParentIndexNumber: ft.disc ?? 1,
      ProductionYear: t.album.year,
      PremiereDate: `${t.album.year}-01-01T00:00:00.0000000Z`,
      Genres: [t.album.genre],
      ProviderIds: {},
      Path: `/media/music/${t.album.albumArtist}/${t.album.album}/${path.basename(t.file)}`,
      Container: ext,
      MediaSources: [{ Size: size, Container: ext }],
      UserData: {
        PlayCount: t.playCount,
        IsFavorite: t.favorite,
        Played: t.playCount > 0,
        ...(t.lastPlayed ? { LastPlayedDate: t.lastPlayed } : {}),
      },
      ImageTags: {},
      ...(opts.coverFile ? { AlbumPrimaryImageTag: "cover-tag" } : {}),
    };
  };

  const requests: JellyfinMock["requests"] = [];
  const server = http.createServer((req, res) => {
    const u = new URL(req.url ?? "/", "http://mock");
    const query = Object.fromEntries([...u.searchParams.entries()].map(([k, v]) => [k.toLowerCase(), v]));
    const authHeader = String(req.headers["authorization"] ?? req.headers["x-emby-authorization"] ?? "");
    const given = String(req.headers["x-emby-token"] ?? "") || /Token="([^"]+)"/.exec(authHeader)?.[1] || query["api_key"] || "";
    const authed = given === token || given === apiKey;
    requests.push({ method: req.method ?? "GET", path: u.pathname, query, authed });

    const json = (status: number, body: unknown) => {
      res.writeHead(status, { "Content-Type": "application/json; charset=utf-8" });
      res.end(JSON.stringify(body));
    };
    const p = u.pathname.replace(/\/+$/, "");

    if (req.method === "POST" && p === "/Users/AuthenticateByName") {
      let body = "";
      req.on("data", (c) => (body += c));
      req.on("end", () => {
        let b: { Username?: string; Pw?: string } = {};
        try {
          b = JSON.parse(body);
        } catch {
          /* empty */
        }
        if (b.Username === user.name && b.Pw === user.password) {
          json(200, { User: { Id: user.id, Name: user.name }, AccessToken: token, ServerId: SERVER_ID });
        } else {
          json(401, { error: "Invalid user or password" });
        }
      });
      return;
    }
    // Like Jellyfin, item images are served without authentication.
    const img = /^\/Items\/([^/]+)\/Images\/Primary$/.exec(p);
    if (img) {
      if (!opts.coverFile) return json(404, { error: "no image" });
      const data = fs.readFileSync(opts.coverFile);
      res.writeHead(200, { "Content-Type": "image/jpeg", "Content-Length": data.length });
      return res.end(data);
    }
    if (!authed) return json(401, { error: "unauthorized" });

    if (p === "/System/Info") return json(200, { ServerName: "Mock Jellyfin Ünïcode", Version: "10.10.7", Id: SERVER_ID });
    if (p === "/Users") return json(200, [{ Id: user.id, Name: user.name }]);
    if (p === "/Users/Me") return json(200, { Id: user.id, Name: user.name });
    if (p === "/Library/VirtualFolders")
      return json(200, [
        { Name: "Music", ItemId: "1ib0000000000000000000000000music", CollectionType: "music" },
        { Name: "Movies", ItemId: "1ib000000000000000000000000movies", CollectionType: "movies" },
      ]);
    if (p === "/Items") {
      const types = (query["includeitemtypes"] ?? "").split(",");
      const favOnly = (query["filters"] ?? "").includes("IsFavorite");
      const start = Number(query["startindex"] ?? 0);
      const limit = query["limit"] !== undefined ? Number(query["limit"]) : 10_000;
      let items: unknown[] = [];
      if (types.includes("Audio")) {
        const parent = query["parentid"];
        const pool = parent && !parent.endsWith("music") ? [] : tracks;
        items = pool.map(audioItem);
      } else if (types.includes("MusicAlbum")) {
        items = opts.albums
          .filter((a) => !favOnly || opts.favoriteAlbums?.includes(a.album))
          .map((a) => ({ Id: albumId(a), Name: a.album, Type: "MusicAlbum", UserData: { IsFavorite: true } }));
      } else if (types.includes("MusicArtist")) {
        items = (opts.favoriteArtists ?? []).map((name) => ({ Id: artistId(name), Name: name, Type: "MusicArtist", UserData: { IsFavorite: true } }));
      } else if (types.includes("Playlist")) {
        items = opts.playlist ? [{ Id: "p1a0000000000000000000000000list", Name: opts.playlist.name, Type: "Playlist", MediaType: "Audio" }] : [];
      }
      return json(200, { Items: items.slice(start, start + limit), TotalRecordCount: items.length, StartIndex: start });
    }
    const pl = /^\/Playlists\/([^/]+)\/Items$/.exec(p);
    if (pl) {
      const titles = opts.playlist?.titles ?? [];
      const items = titles
        .map((title) => tracks.find((t) => t.album.tracks.some((x) => x.title === title && trackFile(t.album, x) === path.basename(t.file))))
        .filter((t): t is MockTrack => !!t)
        .map(audioItem);
      const start = Number(query["startindex"] ?? 0);
      return json(200, { Items: items.slice(start), TotalRecordCount: items.length });
    }
    const dl = /^\/Items\/([^/]+)\/Download$/.exec(p);
    if (dl) {
      const t = tracks.find((x) => x.id === dl[1]);
      if (!t) return json(404, { error: "no such item" });
      const data = fs.readFileSync(t.file);
      res.writeHead(200, { "Content-Type": "application/octet-stream", "Content-Length": data.length });
      return res.end(data);
    }
    json(404, { error: `mock has no ${req.method} ${p}` });
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  const port = (server.address() as { port: number }).port;
  return {
    url: `http://127.0.0.1:${port}`,
    token,
    user,
    tracks,
    requests,
    close: () => new Promise<void>((r) => server.close(() => r())),
  };
}

export const JELLYFIN_API_KEY = "mock-api-key-9b1c";

/**
 * Import page → Jellyfin tab → connect with username and password. The wizard may offer other
 * sign-in methods (Quick Connect, API key) first; pick the password one when it's a separate tab.
 */
export async function connectJellyfinWithPassword(page: Page, url: string, username: string, password: string) {
  await page.getByRole("tab", { name: "Jellyfin", exact: true }).click();
  await page.getByLabel("Server URL").fill(url);
  const passwordTab = page.getByRole("tab", { name: /password/i });
  if (await passwordTab.count()) await passwordTab.click();
  await page.getByLabel("Username", { exact: true }).fill(username);
  await page.getByLabel("Password", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Connect", exact: true }).click();
}
