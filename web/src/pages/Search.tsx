import { type ReactNode, useEffect, useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, Download, Globe, Library, Link2, Play, Search as SearchIcon, X } from "lucide-react";
import { api, type ParsedUrlPreview } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { RemoteProvider, SearchResponse } from "@/api/types";
import { describeFilter, freeText, removeParsedFilter, FILTER_FIELDS } from "@/lib/query";
import { groupAlbums, groupTracks } from "@/lib/remoteGroup";
import { playRemote } from "@/lib/playback";
import { warmUpYouTube } from "@/audio/bridge";
import { providerLabel } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { useAuth } from "@/stores/auth";
import { offlineAlbums, offlineArtists, offlineTracks } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { AlbumCard, ArtistCard, CardGrid } from "@/components/library/Cards";
import { TrackList } from "@/components/library/TrackList";
import { ProviderBadge } from "@/components/library/Badges";
import { PlaylistCard } from "./Playlists";
import { RemoteAlbumCard, RemoteArtistCard, RemoteTrackRow, remoteArtistPath } from "@/components/remote/RemoteItems";
import { acquire, acquireUrl } from "@/components/remote/acquire";
import { Button, LinkButton } from "@/components/ui/Button";
import { Chip, Cover, Empty, ErrorState, Loading, Section, Tabs } from "@/components/ui/Misc";

type Tab = "library" | "remote";
const RECENT = "jammie-recent-searches";

function recentSearches(): string[] {
  try {
    return JSON.parse(localStorage.getItem(RECENT) ?? "[]") as string[];
  } catch {
    return [];
  }
}
function rememberSearch(q: string) {
  const list = [q, ...recentSearches().filter((x) => x !== q)].slice(0, 12);
  localStorage.setItem(RECENT, JSON.stringify(list));
}

const isUrl = (s: string) => /^https?:\/\/\S+$/i.test(s.trim());

export function SearchPage() {
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  // No `tab` = search everywhere; `tab=library` / `tab=remote` = only that one.
  const tab = params.get("tab") as Tab | null;
  const showLibrary = tab !== "remote";
  const showOnline = tab !== "library";
  const offline = useOffline();
  const setScope = (library: boolean, online: boolean) =>
    setParams((p) => {
      const n = new URLSearchParams(p);
      if (library && online) n.delete("tab");
      else n.set("tab", library ? "library" : "remote");
      return n;
    });
  // Each toggle switches its side off or on; at least one side always stays on.
  const toggleLibrary = () => (showLibrary ? showOnline && setScope(false, true) : setScope(true, true));
  const toggleOnline = () => (showOnline ? showLibrary && setScope(true, false) : setScope(true, true));
  const setQ = (v: string) =>
    setParams((p) => {
      const n = new URLSearchParams(p);
      if (v) n.set("q", v);
      else n.delete("q");
      return n;
    });

  useEffect(() => {
    if (q.trim().length > 1 && !isUrl(q)) {
      const t = setTimeout(() => rememberSearch(q.trim()), 1500);
      return () => clearTimeout(t);
    }
  }, [q]);

  return (
    <div>
      <div className="mb-6 flex flex-wrap items-center gap-3">
        <h1 className="text-3xl font-extrabold tracking-tight">Search</h1>
        <div className="flex items-center gap-2" role="group" aria-label="Where to search">
          <ScopeToggle active={showLibrary} onClick={toggleLibrary} icon={<Library className="size-3.5" />} label="Library" />
          <ScopeToggle active={showOnline} onClick={toggleOnline} icon={<Globe className="size-3.5" />} label="Online" />
        </div>
      </div>
      {isUrl(q) && !offline ? (
        <UrlPreview url={q.trim()} />
      ) : !q.trim() ? (
        <SearchHome onPick={setQ} />
      ) : !showLibrary ? (
        offline ? <Empty title="Online search needs a connection" /> : <RemoteResults q={q} />
      ) : offline ? (
        <OfflineResults q={q} />
      ) : showOnline ? (
        <EverywhereResults q={q} setQ={setQ} />
      ) : (
        <LocalResults q={q} setQ={setQ} />
      )}
    </div>
  );
}

function ScopeToggle({ active, onClick, icon, label }: { active: boolean; onClick: () => void; icon: ReactNode; label: string }) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      title={active ? `Don't search ${label.toLowerCase()}` : `Also search ${label.toLowerCase()}`}
      className={cn(
        "inline-flex h-8 items-center gap-1.5 rounded-full border px-3.5 text-sm font-medium transition",
        active ? "border-accent bg-accent-soft text-white" : "border-line bg-white/5 text-muted hover:bg-white/10 hover:text-white",
      )}
    >
      {icon} {label}
    </button>
  );
}

/** Library results first, then online. Field filters (genre:, year:…) only mean something in the
 *  library, so online gets the free-text part, and is skipped when there is none. */
function EverywhereResults({ q, setQ }: { q: string; setQ: (v: string) => void }) {
  const text = freeText(q).trim();
  return (
    <div className="space-y-10">
      <div>
        <h2 className="mb-4 flex items-center gap-2 text-xs font-semibold tracking-wider text-muted uppercase">
          <Library className="size-3.5" /> In your library
        </h2>
        <LocalResults q={q} setQ={setQ} withOnline />
      </div>
      {text && (
        <div>
          <h2 className="mb-4 flex items-center gap-2 text-xs font-semibold tracking-wider text-muted uppercase">
            <Globe className="size-3.5" /> Online
          </h2>
          <RemoteResults q={text} />
        </div>
      )}
    </div>
  );
}

function SearchHome({ onPick }: { onPick: (q: string) => void }) {
  const [recent, setRecent] = useState(recentSearches);
  const forget = (r: string | null) => {
    const next = r === null ? [] : recent.filter((x) => x !== r);
    localStorage.setItem(RECENT, JSON.stringify(next));
    setRecent(next);
  };
  return (
    <div className="grid gap-8 lg:grid-cols-2">
      <div>
        <div className="mb-3 flex items-center gap-3">
          <h2 className="flex-1 text-lg font-bold">Recent searches</h2>
          {recent.length > 0 && (
            <Button size="sm" variant="ghost" onClick={() => forget(null)}>
              Clear
            </Button>
          )}
        </div>
        {recent.length === 0 ? (
          <p className="text-sm text-muted">Nothing yet. Press / anywhere to search.</p>
        ) : (
          <div className="flex flex-wrap gap-2">
            {recent.map((r) => (
              <span key={r} className="group inline-flex max-w-full items-center rounded-full border border-line bg-white/5 text-xs text-white/85 transition hover:bg-white/10">
                <button type="button" dir="auto" className="truncate rounded-l-full py-1.5 pr-1 pl-3 hover:text-white" onClick={() => onPick(r)}>
                  {r}
                </button>
                <button
                  type="button"
                  aria-label={`Remove “${r}” from recent searches`}
                  title="Remove"
                  className="mr-1 flex size-5 items-center justify-center rounded-full text-white/40 hover:bg-white/10 hover:text-white"
                  onClick={() => forget(r)}
                >
                  <X className="size-3" />
                </button>
              </span>
            ))}
          </div>
        )}
        <h2 className="mt-8 mb-3 text-lg font-bold">Paste a link</h2>
        <p className="text-sm text-muted">
          Paste a YouTube, SoundCloud, Bandcamp or Spotify URL into the search box to preview it, stream it or download it into your library.
        </p>
      </div>
      <div>
        <h2 className="mb-3 text-lg font-bold">Search language</h2>
        <ul className="space-y-1.5 text-sm">
          {FILTER_FIELDS.map((f) => (
            <li key={f.field} className="flex gap-3">
              <button type="button" className="w-40 shrink-0 text-left font-mono text-xs text-accent hover:underline" onClick={() => onPick(f.example)}>
                {f.example}
              </button>
              <span className="text-muted">{f.help}</span>
            </li>
          ))}
          <li className="flex gap-3">
            <button type="button" className="w-40 shrink-0 text-left font-mono text-xs text-accent hover:underline" onClick={() => onPick("-genre:metal")}>
              -genre:metal
            </button>
            <span className="text-muted">Prefix with - to exclude</span>
          </li>
          <li className="flex gap-3">
            <span className="w-40 shrink-0 font-mono text-xs text-white/60">"exact phrase"</span>
            <span className="text-muted">Quoted phrase</span>
          </li>
        </ul>
      </div>
    </div>
  );
}

function LocalResults({ q, setQ, withOnline = false }: { q: string; setQ: (v: string) => void; withOnline?: boolean }) {
  const r = useQuery({ queryKey: qk.search(q), queryFn: ({ signal }) => api.search.local({ q, limit: 30 }, signal), placeholderData: (prev) => prev });
  if (r.isPending) return <Loading />;
  if (r.isError) return <ErrorState error={r.error} retry={() => void r.refetch()} />;
  const d = r.data;
  const nothing = !d.artists.length && !d.albums.length && !d.tracks.length && !d.playlists.length && !d.genres.length && !d.tags.length;
  return (
    <div className={cn(r.isFetching && "opacity-70 transition-opacity")}>
      <QueryChips d={d} q={q} setQ={setQ} />
      {nothing && withOnline ? (
        <p className="text-sm text-muted">No matches in your library.</p>
      ) : nothing ? (
        <Empty icon={<SearchIcon className="size-10" />} title="No matches in your library" action={
            <LinkButton to={`/search?tab=remote&q=${encodeURIComponent(q)}`} icon={<Globe className="size-4" />}>
              Search online
            </LinkButton>
          }>
          Try fewer words, or look for it on YouTube, SoundCloud, Bandcamp and Spotify.
        </Empty>
      ) : (
        <>
          <TopHit d={d} />
          {d.tracks.length > 0 && (
            <Section title="Songs">
              <TrackList tracks={d.tracks} context={{ kind: "search", id: null }} />
            </Section>
          )}
          {d.artists.length > 0 && (
            <Section title="Artists">
              <CardGrid size="sm">
                {d.artists.map((a) => (
                  <ArtistCard key={a.id} artist={a} />
                ))}
              </CardGrid>
            </Section>
          )}
          {d.albums.length > 0 && (
            <Section title="Albums">
              <CardGrid>
                {d.albums.map((a) => (
                  <AlbumCard key={a.id} album={a} />
                ))}
              </CardGrid>
            </Section>
          )}
          {d.playlists.length > 0 && (
            <Section title="Playlists">
              <CardGrid>
                {d.playlists.map((p) => (
                  <PlaylistCard key={p.id} p={p} />
                ))}
              </CardGrid>
            </Section>
          )}
          {(d.genres.length > 0 || d.tags.length > 0) && (
            <Section title="Genres & tags">
              <div className="flex flex-wrap gap-2">
                {d.genres.map((g) => (
                  <Chip key={g.id} to={`/genres/${g.id}`}>
                    {g.name}
                  </Chip>
                ))}
                {d.tags.map((t) => (
                  <Chip key={t.id} to={`/tags/${t.id}`} color={t.color}>
                    {t.name}
                  </Chip>
                ))}
              </div>
            </Section>
          )}
          <p className="text-xs text-faint">
            {d.fuzzy ? "No exact matches — showing similar results. " : ""}
            {d.took_ms} ms
            {!withOnline && (
              <>
                {" · "}
                <Link to={`/search?tab=remote&q=${encodeURIComponent(q)}`} className="hover:underline">
                  Search online instead
                </Link>
              </>
            )}
          </p>
        </>
      )}
    </div>
  );
}

function QueryChips({ d, q, setQ }: { d: SearchResponse; q: string; setQ: (v: string) => void }) {
  const pq = d.query;
  if (!pq.filters.length && !pq.warnings.length && !pq.phrases.length && !pq.sort) return null;
  return (
    <div className="mb-6 flex flex-wrap items-center gap-1.5">
      <span className="mr-1 text-xs text-muted">Understood as:</span>
      {pq.terms.length > 0 && <Chip>words: {pq.terms.join(" ")}</Chip>}
      {pq.phrases.map((p) => (
        <Chip key={p}>“{p}”</Chip>
      ))}
      {pq.filters.map((f, i) => (
        <Chip key={i} active onRemove={() => setQ(removeParsedFilter(q, f))}>
          {describeFilter(f)}
        </Chip>
      ))}
      {pq.sort && <Chip>sorted by {pq.sort}</Chip>}
      {pq.warnings.map((w) => (
        <span key={w} className="inline-flex items-center gap-1 text-xs text-amber-300">
          <AlertTriangle className="size-3.5" /> {w}
        </span>
      ))}
    </div>
  );
}

function TopHit({ d }: { d: SearchResponse }) {
  if (!d.top) return null;
  const { kind, id } = d.top;
  const artist = kind === "artist" ? d.artists.find((a) => a.id === id) : undefined;
  const album = kind === "album" ? d.albums.find((a) => a.id === id) : undefined;
  const track = kind === "track" ? d.tracks.find((t) => t.id === id) : undefined;
  if (!artist && !album && !track) return null;
  const to = artist ? `/artists/${artist.id}` : album ? `/albums/${album.id}` : `/tracks/${track!.id}`;
  const title = artist?.name ?? album?.title ?? track!.title;
  const sub = artist ? "Artist" : album ? `Album · ${album.artist_credit}` : `Song · ${track!.artist_credit}`;
  return (
    <Link to={to} className="mb-8 flex max-w-xl items-center gap-5 rounded-2xl bg-white/6 p-5 transition hover:bg-white/10">
      {artist ? (
        <ArtistCardImage hash={artist.image} name={artist.name} />
      ) : (
        <Cover hash={album?.cover ?? track?.cover} alt={title} size={256} className="size-24 shadow-xl" />
      )}
      <div className="min-w-0">
        <div className="text-xs text-muted uppercase">Top result</div>
        <div dir="auto" className="truncate text-2xl font-extrabold">
          {title}
        </div>
        <div dir="auto" className="truncate text-sm text-muted">
          {sub}
        </div>
      </div>
    </Link>
  );
}

function ArtistCardImage({ hash, name }: { hash: string | null; name: string }) {
  return <Cover hash={hash} alt={name} seed={name} size={256} className="size-24 shadow-xl" rounded="rounded-full" />;
}

function OfflineResults({ q }: { q: string }) {
  const res = useLiveQuery(
    async () => ({ artists: await offlineArtists({ q }), albums: await offlineAlbums({ q }, "title"), tracks: await offlineTracks({ q }) }),
    [q],
  );
  if (!res) return <Loading />;
  return (
    <div>
      <p className="mb-4 text-sm text-muted">Offline — searching what's synced to this device.</p>
      {res.tracks.length > 0 && (
        <Section title="Songs">
          <TrackList tracks={res.tracks.slice(0, 50)} />
        </Section>
      )}
      {res.artists.length > 0 && (
        <Section title="Artists">
          <CardGrid size="sm">
            {res.artists.slice(0, 24).map((a) => (
              <ArtistCard key={a.id} artist={a} />
            ))}
          </CardGrid>
        </Section>
      )}
      {res.albums.length > 0 && (
        <Section title="Albums">
          <CardGrid>
            {res.albums.slice(0, 24).map((a) => (
              <AlbumCard key={a.id} album={a} />
            ))}
          </CardGrid>
        </Section>
      )}
      {!res.tracks.length && !res.artists.length && !res.albums.length && <Empty title="No matches offline" />}
    </div>
  );
}

const ALL_PROVIDERS: RemoteProvider[] = ["youtube", "soundcloud", "bandcamp", "spotify"];

function RemoteResults({ q }: { q: string }) {
  const features = useAuth((s) => s.server?.features);
  const enabled = ALL_PROVIDERS.filter((p) => !features || features[p]);
  const [providers, setProviders] = useState<RemoteProvider[]>(enabled);
  const [kind, setKind] = useState<"all" | "track" | "album" | "artist">("all");
  const providerParam = providers.length === enabled.length ? "" : providers.join(",");
  const r = useQuery({
    queryKey: qk.remoteSearch(q, providerParam, ""),
    queryFn: ({ signal }) => api.remote.search({ q, ...(providerParam ? { providers: providerParam } : {}), limit: 25 }, signal),
    staleTime: 5 * 60_000,
    enabled: providers.length > 0,
  });
  const tracks = useMemo(() => groupTracks(r.data?.results.flatMap((x) => x.tracks) ?? []), [r.data]);
  const albums = useMemo(() => groupAlbums(r.data?.results.flatMap((x) => x.albums) ?? []), [r.data]);
  const artists = r.data?.results.flatMap((x) => x.artists) ?? [];
  const errors = r.data?.results.filter((x) => x.error) ?? [];
  const streamable = tracks.map((g) => g.all.find((t) => t.streamable)).filter((t): t is NonNullable<typeof t> => !!t);
  const hasYouTube = tracks.some((g) => g.all.some((t) => t.provider === "youtube"));
  useEffect(() => {
    if (hasYouTube) warmUpYouTube();
  }, [hasYouTube]);

  return (
    <div>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        {enabled.map((p) => (
          <Chip
            key={p}
            active={providers.includes(p)}
            onClick={() => setProviders((cur) => (cur.includes(p) ? cur.filter((x) => x !== p) : [...cur, p]))}
          >
            {providerLabel(p)}
          </Chip>
        ))}
        <span className="mx-2 h-5 w-px bg-line" />
        <Tabs
          value={kind}
          onChange={setKind}
          tabs={[
            { value: "all", label: "All" },
            { value: "track", label: "Songs", count: tracks.length || undefined },
            { value: "album", label: "Albums", count: albums.length || undefined },
            { value: "artist", label: "Artists", count: artists.length || undefined },
          ]}
        />
      </div>
      {errors.map((e) => (
        <p key={e.provider} className="mb-2 flex items-center gap-2 text-xs text-amber-300">
          <AlertTriangle className="size-3.5" /> {providerLabel(e.provider)}: {e.error}
        </p>
      ))}
      {r.isPending && providers.length > 0 && <Loading label="Searching YouTube, SoundCloud, Bandcamp, Spotify…" />}
      {r.isError && <ErrorState error={r.error} retry={() => void r.refetch()} />}
      {r.data && !tracks.length && !albums.length && !artists.length && <Empty title="Nothing found online" />}
      {(kind === "all" || kind === "track") && tracks.length > 0 && (
        <Section
          title="Songs"
          subtitle="The same song from several sources is shown once — badges show where else it's available."
          action={
            streamable.length > 0 && (
              <Button size="sm" icon={<Play className="size-4 fill-current" />} onClick={() => playRemote(streamable, "now")}>
                Play all
              </Button>
            )
          }
        >
          {tracks.slice(0, kind === "all" ? 10 : undefined).map((g) => (
            <RemoteTrackRow
              key={g.key}
              t={g.primary}
              index={streamable.indexOf(g.primary)}
              list={streamable}
              extra={
                g.all.length > 1 ? (
                  <span className="hidden items-center gap-1 sm:inline-flex" title="Also available on">
                    {g.all
                      .filter((x) => x !== g.primary)
                      .map((x) => (
                        <a
                          key={`${x.provider}:${x.id}`}
                          href={x.url}
                          target="_blank"
                          rel="noreferrer noopener"
                          title={`Open on ${providerLabel(x.provider)}`}
                          className="rounded opacity-60 hover:opacity-100 focus-visible:opacity-100"
                        >
                          <ProviderBadge provider={x.provider} />
                        </a>
                      ))}
                  </span>
                ) : null
              }
            />
          ))}
        </Section>
      )}
      {(kind === "all" || kind === "album") && albums.length > 0 && (
        <Section title="Albums">
          <CardGrid>
            {albums.slice(0, kind === "all" ? 12 : undefined).map((g) => (
              <RemoteAlbumCard
                key={g.key}
                a={g.primary}
                subtitle={
                  <>
                    {g.primary.artist_id ? (
                      <Link to={remoteArtistPath({ provider: g.primary.provider, id: g.primary.artist_id })} dir="auto" className="hover:text-white hover:underline">
                        {g.primary.artist}
                      </Link>
                    ) : (
                      <span dir="auto">{g.primary.artist}</span>
                    )}
                    {g.primary.year ? ` · ${g.primary.year}` : ""}
                    {g.all.length > 1 ? ` · ${g.all.length} sources` : ""}
                  </>
                }
              />
            ))}
          </CardGrid>
        </Section>
      )}
      {(kind === "all" || kind === "artist") && artists.length > 0 && (
        <Section title="Artists">
          <CardGrid size="sm">
            {artists.slice(0, kind === "all" ? 12 : undefined).map((a) => (
              <RemoteArtistCard key={`${a.provider}:${a.id}`} a={a} />
            ))}
          </CardGrid>
        </Section>
      )}
    </div>
  );
}

function UrlPreview({ url }: { url: string }) {
  const r = useQuery({ queryKey: ["parse-url", url], queryFn: () => api.remote.parseUrl({ url }), staleTime: 10 * 60_000, retry: false });
  return (
    <div className="max-w-3xl">
      <div className="mb-4 flex items-center gap-2 text-sm text-muted">
        <Link2 className="size-4" /> <span className="truncate">{url}</span>
      </div>
      {r.isPending && <Loading label="Reading link…" />}
      {r.isError && (
        <div className="rounded-xl border border-line p-4">
          <ErrorState error={r.error} />
          <div className="flex justify-center">
            <Button variant="primary" icon={<Download className="size-4" />} onClick={() => void acquireUrl(url)}>
              Try downloading anyway
            </Button>
          </div>
        </div>
      )}
      {r.data && <UrlPreviewBody p={r.data} url={url} />}
    </div>
  );
}

function UrlPreviewBody({ p, url }: { p: ParsedUrlPreview; url: string }) {
  const tracks = p.track ? [p.track] : (p.album?.tracks ?? p.playlist?.tracks ?? p.artist?.top_tracks ?? []);
  const title = p.track?.title ?? p.album?.title ?? p.playlist?.title ?? p.artist?.artist.name ?? "Link";
  const sub = p.track?.artist ?? p.album?.artist ?? (p.artist ? providerLabel(p.artist.artist.provider) : `${tracks.length} tracks`);
  const art = p.track?.artwork_url ?? p.album?.artwork_url ?? p.playlist?.artwork_url ?? p.artist?.artist.image_url ?? null;
  const libraryId = p.track?.library_track_id ?? p.album?.library_album_id ?? p.artist?.artist.library_artist_id ?? null;
  const libraryPath = p.track?.library_track_id ? `/tracks/${libraryId}` : p.album?.library_album_id ? `/albums/${libraryId}` : p.artist?.artist.library_artist_id ? `/artists/${libraryId}` : null;
  return (
    <div>
      <div className="mb-6 flex items-center gap-5">
        <Cover url={art} alt={title} seed={url} className="size-32 shadow-xl" rounded={p.kind === "artist" ? "rounded-full" : "rounded-lg"} />
        <div className="min-w-0">
          <div className="text-xs text-muted uppercase">{p.kind}</div>
          <h2 dir="auto" className="truncate text-2xl font-extrabold">
            {title}
          </h2>
          <div dir="auto" className="truncate text-sm text-muted">
            {sub}
          </div>
          <div className="mt-3 flex flex-wrap gap-2">
            {tracks.some((t) => t.streamable) && (
              <Button variant="primary" icon={<Play className="size-4 fill-current" />} onClick={() => playRemote(tracks, "now")}>
                Play
              </Button>
            )}
            {p.kind !== "artist" && (
              <Button
                icon={<Download className="size-4" />}
                onClick={() => {
                  if (p.track) void acquire(p.track.provider, "track", p.track.id, p.track.title);
                  else if (p.album) void acquire(p.album.provider, "album", p.album.id, p.album.title);
                  else void acquireUrl(url);
                }}
              >
                Download to library
              </Button>
            )}
            {libraryPath && (
              <LinkButton to={libraryPath} variant="ghost">
                Open in library
              </LinkButton>
            )}
          </div>
        </div>
      </div>
      {tracks.length > 1 && tracks.map((t, i) => <RemoteTrackRow key={`${t.provider}:${t.id}`} t={t} index={i} list={tracks.filter((x) => x.streamable)} />)}
      {p.artist && p.artist.albums.length > 0 && (
        <Section title="Albums">
          <CardGrid>
            {p.artist.albums.map((a) => (
              <RemoteAlbumCard key={`${a.provider}:${a.id}`} a={a} />
            ))}
          </CardGrid>
        </Section>
      )}
      <Button variant="ghost" size="sm" icon={<X className="size-4" />} onClick={() => history.back()}>
        Close
      </Button>
    </div>
  );
}
