import { useMemo, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CloudDownload,
  Download,
  GitMerge,
  ListEnd,
  ListPlus,
  ListStart,
  MoreHorizontal,
  Pencil,
  Play,
  Radio,
  RefreshCw,
  Search,
  Shuffle,
  Tags,
} from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { AlbumSummary, ArtistDetail, SimilarArtist } from "@/api/types";
import { albumTypeLabel, plural, providerLabel, relativeTime } from "@/lib/format";
import { artistTrackList, playArtist, startRadio } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { useDownloads } from "@/stores/downloads";
import { useUi } from "@/stores/ui";
import { setLoved, setRating } from "@/offline/actions";
import { pin, unpin } from "@/offline/downloads";
import { offlineArtist } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { AlbumCard, ArtistCard, CardGrid } from "@/components/library/Cards";
import { TrackList } from "@/components/library/TrackList";
import { useMenus } from "@/components/menus/menus";
import { GenreChips, LinksList, TagChips } from "@/components/library/Meta";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { Button, IconButton } from "@/components/ui/Button";
import { Switch } from "@/components/ui/Inputs";
import { ArtistImage, Empty, ErrorState, Loading, LoveButton, Rating, Section, Tabs } from "@/components/ui/Misc";
import { MergeDialog } from "@/components/metadata/MergeDialog";
import { DiscographyItem } from "@/components/remote/DiscographyItem";
import { OnlineTopTracks } from "@/pages/Remote";
import { OnlineArtistCard } from "@/components/remote/RemoteItems";
import { useOnlineArtist } from "@/lib/onlineArtist";
const toast = toastFor("library");

type Tab = "overview" | "discography" | "similar" | "about";

const TYPE_ORDER = ["album", "ep", "single", "compilation", "live", "soundtrack", "remix", "mixtape", "broadcast", "other"];

function groupByType<T>(items: T[], type: (t: T) => string | null): [string, T[]][] {
  const m = new Map<string, T[]>();
  for (const it of items) {
    const k = type(it) ?? "other";
    m.set(k, [...(m.get(k) ?? []), it]);
  }
  return [...m.entries()].sort((a, b) => TYPE_ORDER.indexOf(a[0]) - TYPE_ORDER.indexOf(b[0]));
}

export function ArtistPage() {
  const { id = "" } = useParams();
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.artist(id), queryFn: () => api.artists.get(id), enabled: !offline });
  const off = useLiveQuery(() => offlineArtist(id), [id], offline);
  if (offline) {
    if (off === undefined) return <Loading />;
    if (!off) return <Empty title="Artist not available offline" />;
    return <OfflineArtist artist={off.artist} albums={off.albums} />;
  }
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  return <ArtistView d={q.data} />;
}

function OfflineArtist({ artist, albums }: { artist: ArtistDetail["artist"]; albums: AlbumSummary[] }) {
  return (
    <div>
      <div className="mb-6 flex flex-col items-center gap-6 sm:flex-row sm:items-end">
        <ArtistImage hash={artist.image} name={artist.name} size={512} className="size-40 shadow-2xl shadow-black/50 sm:size-52" />
        <div className="min-w-0 flex-1 text-center sm:text-left">
          <div className="mb-1 text-xs font-semibold tracking-wide text-white/70 uppercase">Artist</div>
          <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
            {artist.name}
          </h1>
          <p className="mt-2 text-sm text-muted">{plural(albums.length, "album")}</p>
        </div>
      </div>
      <div className="mb-6 flex flex-wrap items-center gap-2">
        <Button variant="primary" size="lg" icon={<Play className="size-5 fill-current" />} disabled={!albums.length} onClick={() => void playArtist(artist.id, "now", false)}>
          Play
        </Button>
        <Button size="lg" className="max-sm:px-3.5" icon={<Shuffle className="size-4" />} disabled={!albums.length} onClick={() => void playArtist(artist.id, "now", true)}>
          <span className="max-sm:sr-only">Shuffle</span>
        </Button>
      </div>
      <CardGrid>
        {albums.map((a) => (
          <AlbumCard key={a.id} album={a} />
        ))}
      </CardGrid>
    </div>
  );
}

function ArtistView({ d }: { d: ArtistDetail }) {
  const a = d.artist;
  const navigate = useNavigate();
  const menus = useMenus();
  // Keep the tab in the URL so Back returns to it (e.g. after opening an album from Discography).
  const [params, setParams] = useSearchParams();
  const tabParam = params.get("tab");
  const tab: Tab = tabParam === "discography" || tabParam === "similar" || tabParam === "about" ? tabParam : "overview";
  const setTab = (t: Tab) =>
    setParams(
      (p) => {
        const n = new URLSearchParams(p);
        if (t === "overview") n.delete("tab");
        else n.set("tab", t);
        return n;
      },
      { replace: true },
    );
  const [merge, setMerge] = useState(false);
  const pinned = useDownloads((s) => s.pins.some((p) => p.entity_type === "artist" && p.entity_id === a.id));
  const enrich = async () => {
    try {
      await api.artists.enrich(a.id);
      toast.success("Refreshing artist info");
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  const years = [d.begin_date?.slice(0, 4), d.end_date?.slice(0, 4)].filter(Boolean).join("–");

  return (
    <div>
      <div className="mb-6 flex flex-col items-center gap-6 sm:flex-row sm:items-end">
        <div onContextMenu={(e) => menus.artist(e, a)}>
          <ArtistImage hash={a.image} name={a.name} size={512} className="size-40 shadow-2xl shadow-black/50 sm:size-52" />
        </div>
        <div className="min-w-0 flex-1 text-center sm:text-left">
          <div className="mb-1 text-xs font-semibold tracking-wide text-white/70 uppercase">
            {[d.kind ?? "Artist", d.country, years].filter(Boolean).join(" · ")}
          </div>
          <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
            {a.name}
          </h1>
          {a.disambiguation && <p className="mt-1 text-sm text-muted">{a.disambiguation}</p>}
          <p className="mt-2 text-sm text-muted">
            {plural(a.album_count, "album")} · {plural(a.track_count, "song")}
            {d.stats.play_count ? ` · ${plural(d.stats.play_count, "play")}` : ""}
            {d.stats.last_played_at ? ` · last played ${relativeTime(d.stats.last_played_at)}` : ""}
          </p>
          <div className="mt-3 flex flex-wrap items-center justify-center gap-4 sm:justify-start">
            <Rating value={a.rating} onChange={(v) => void setRating("artist", a.id, v)} />
            <LoveButton loved={a.loved} onChange={(v) => void setLoved("artist", a.id, v)} />
          </div>
        </div>
      </div>

      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Button variant="primary" size="lg" icon={<Play className="size-5 fill-current" />} onClick={() => void playArtist(a.id, "now", false)}>
          Play
        </Button>
        <Button size="lg" className="max-sm:px-3.5" icon={<Shuffle className="size-4" />} onClick={() => void playArtist(a.id, "now", true)}>
          <span className="max-sm:sr-only">Shuffle</span>
        </Button>
        <IconButton size="lg" label="Start radio" onClick={() => void startRadio([{ kind: "artist", id: a.id }], {}, a.name)}>
          <Radio className="size-5" />
        </IconButton>
        <IconButton size="lg" label={pinned ? "Remove download" : "Download for offline"} active={pinned} onClick={() => void (pinned ? unpin("artist", a.id) : pin("artist", a.id))}>
          {pinned ? <CloudDownload className="size-5 text-emerald-300" /> : <Download className="size-5" />}
        </IconButton>
        <IconButton
          size="lg"
          label="More"
          onClick={(e) =>
            openMenuAt(
              e,
              [
                { label: "Play next", icon: <ListStart className="size-4" />, onSelect: () => void playArtist(a.id, "next") },
                { label: "Add to queue", icon: <ListEnd className="size-4" />, onSelect: () => void playArtist(a.id, "end") },
                {
                  label: "Add to playlist…",
                  icon: <ListPlus className="size-4" />,
                  onSelect: async () => useUi.getState().openAddToPlaylist({ tracks: await artistTrackList(a.id), remote: [] }),
                },
                { separator: true },
                { label: "Edit metadata…", icon: <Pencil className="size-4" />, onSelect: () => useUi.getState().openEdit({ kind: "artist", id: a.id }) },
                {
                  label: "Edit tags…",
                  icon: <Tags className="size-4" />,
                  onSelect: () => useUi.getState().openTagEditor({ entity: "artist", id: a.id, label: a.name, tags: d.tags.map((t) => t.name) }),
                },
                { label: "Refresh metadata", icon: <RefreshCw className="size-4" />, onSelect: () => void enrich() },
                { label: "Merge duplicates into this…", icon: <GitMerge className="size-4" />, onSelect: () => setMerge(true) },
                { label: "Find online", icon: <Search className="size-4" />, onSelect: () => navigate(`/search?tab=remote&q=${encodeURIComponent(a.name)}`) },
              ],
              a.name,
            )
          }
        >
          <MoreHorizontal className="size-5" />
        </IconButton>
      </div>
      <div className="mb-6 space-y-2">
        <GenreChips genres={d.genres} />
        <TagChips tags={d.tags} target={{ entity: "artist", id: a.id, label: a.name }} />
      </div>

      <Tabs<Tab>
        className="mb-6"
        value={tab}
        onChange={setTab}
        tabs={[
          { value: "overview", label: "Overview" },
          { value: "discography", label: "Discography" },
          { value: "similar", label: "Similar artists" },
          { value: "about", label: "About" },
        ]}
      />
      {tab === "overview" && <Overview d={d} />}
      {tab === "discography" && <DiscographyTab artistId={a.id} artistName={a.name} />}
      {tab === "similar" && <SimilarTab artistId={a.id} />}
      {tab === "about" && <About d={d} />}
      <MergeDialog kind="artist" id={a.id} label={a.name} open={merge} onClose={() => setMerge(false)} />
    </div>
  );
}

function Overview({ d }: { d: ArtistDetail }) {
  const [all, setAll] = useState(false);
  const groups = useMemo(() => groupByType(d.albums, (a) => a.album_type), [d.albums]);
  // The artist's top tracks online (every provider it's on), owned ones marked.
  const offline = useOffline();
  const found = useQuery({
    queryKey: ["artist-elsewhere", d.artist.id],
    queryFn: () => api.artists.elsewhere(d.artist.id),
    enabled: !offline,
    staleTime: 60 * 60_000,
    retry: false,
  });
  const online = useOnlineArtist(found.data);
  return (
    <>
      {online.data && <OnlineTopTracks m={online.data} />}
      {d.top_tracks.length > 0 && (
        <Section title="Most played by you">
          <TrackList tracks={d.top_tracks.slice(0, all ? 10 : 5)} context={{ kind: "artist", id: d.artist.id }} showArtist={false} showPlays />
          {d.top_tracks.length > 5 && (
            <div className="mt-3">
              <Button size="sm" variant="ghost" onClick={() => setAll(!all)}>
                {all ? "Show less" : "Show more"}
              </Button>
            </div>
          )}
        </Section>
      )}
      {groups.map(([type, albums]) => (
        <Section key={type} title={`${albumTypeLabel(type)}${albums.length > 1 && type !== "other" ? "s" : ""}`}>
          <CardGrid>
            {[...albums]
              .sort((x, y) => (y.year ?? 0) - (x.year ?? 0))
              .map((al) => (
                <AlbumCard key={al.id} album={al} subtitle={`${al.year ?? "—"} · ${plural(al.track_count, "song")}`} />
              ))}
          </CardGrid>
        </Section>
      ))}
      {d.appears_on.length > 0 && (
        <Section title="Appears on">
          <CardGrid>
            {d.appears_on.map((al) => (
              <AlbumCard key={al.id} album={al} />
            ))}
          </CardGrid>
        </Section>
      )}
      {d.albums.length === 0 && d.appears_on.length === 0 && <Empty title="No albums in your library" />}
    </>
  );
}

function DiscographyTab({ artistId, artistName }: { artistId: string; artistName: string }) {
  const qc = useQueryClient();
  const [missingOnly, setMissingOnly] = useState(false);
  const [showDismissed, setShowDismissed] = useState(false);
  const q = useQuery({
    queryKey: qk.discography(artistId),
    queryFn: () => api.artists.discography(artistId),
    refetchInterval: (query) => (query.state.data?.refreshing ? 3000 : false),
  });
  const refresh = async () => {
    try {
      await api.artists.refreshDiscography(artistId);
      void qc.invalidateQueries({ queryKey: qk.discography(artistId) });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  if (q.isPending) return <Loading label="Loading discography…" />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const entries = q.data.entries.filter((e) => (showDismissed || !e.dismissed) && (!missingOnly || !e.library_album));
  const groups = groupByType(entries, (e) => e.album_type);
  const missing = q.data.entries.filter((e) => !e.library_album && !e.dismissed).length;
  return (
    <div>
      <div className="mb-4 flex flex-wrap items-center gap-4">
        <p className="text-sm text-muted">
          {plural(q.data.entries.length, "release")} · {missing} not in library
          {q.data.refreshed_at ? ` · updated ${relativeTime(q.data.refreshed_at)}` : ""}
        </p>
        <Switch checked={missingOnly} onChange={setMissingOnly} label="Missing only" />
        <Switch checked={showDismissed} onChange={setShowDismissed} label="Show dismissed" />
        <Button size="sm" className="ml-auto" icon={<RefreshCw className={cn("size-4", q.data.refreshing && "animate-spin")} />} disabled={q.data.refreshing} onClick={() => void refresh()}>
          {q.data.refreshing ? "Refreshing…" : "Refresh"}
        </Button>
      </div>
      {entries.length === 0 && <Empty title={q.data.refreshing ? "Looking up releases…" : "No releases"} />}
      {groups.map(([type, list]) => (
        <Section key={type} title={`${albumTypeLabel(type)}${list.length > 1 && type !== "other" ? "s" : ""}`}>
          <div className="grid grid-cols-1 gap-2 md:grid-cols-2 2xl:grid-cols-3">
            {list.map((e) => (
              <DiscographyItem key={e.id} e={e} artistId={artistId} artistName={artistName} />
            ))}
          </div>
        </Section>
      ))}
    </div>
  );
}

function SimilarTab({ artistId }: { artistId: string }) {
  const q = useQuery({ queryKey: qk.artistSimilar(artistId), queryFn: () => api.artists.similar(artistId), staleTime: 10 * 60_000 });
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  return (
    <>
      <Section title="In your library">
        {q.data.in_library.length === 0 ? (
          <Empty compact title="No similar artists in your library" />
        ) : (
          <CardGrid size="sm">
            {q.data.in_library.map((s) => s.artist && <ArtistCard key={s.artist.id} artist={s.artist} subtitle={<SimilarWhy s={s} />} />)}
          </CardGrid>
        )}
      </Section>
      {q.data.not_in_library.length > 0 && (
        <Section title="Similar artists you don't have">
          <CardGrid size="sm">
            {q.data.not_in_library.map((s) => (
              <OnlineArtistCard key={s.name} a={{ name: s.name }} image={s.image_url} subtitle={<SimilarWhy s={s} />} />
            ))}
          </CardGrid>
        </Section>
      )}
    </>
  );
}

function SimilarWhy({ s }: { s: SimilarArtist }) {
  return (
    <span title={s.reasons.map((r) => r.label).join("\n")}>
      {Math.round(s.score * 100)}% · {s.reasons[0]?.label ?? "similar"}
    </span>
  );
}

function About({ d }: { d: ArtistDetail }) {
  return (
    <div className="grid gap-8 lg:grid-cols-[2fr_1fr]">
      <div>
        {d.bio ? (
          <>
            <p dir="auto" className="text-sm leading-relaxed whitespace-pre-line text-white/85">
              {d.bio}
            </p>
            {d.bio_source && <p className="mt-2 text-xs text-faint">Source: {providerLabel(d.bio_source)}</p>}
          </>
        ) : (
          <Empty compact title="No biography" />
        )}
      </div>
      <div className="space-y-4">
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
          {(
            [
              ["Type", d.kind],
              ["Country", d.country],
              ["Active", [d.begin_date, d.end_date].filter(Boolean).join(" – ") || null],
              ["Sort name", d.artist.sort_name],
              ["MusicBrainz", d.mbid],
            ] as [string, string | null][]
          )
            .filter(([, v]) => v)
            .map(([k, v]) => (
              <div key={k} className="contents">
                <dt className="text-muted">{k}</dt>
                <dd dir="auto" className="min-w-0 truncate">
                  {k === "MusicBrainz" ? (
                    <a className="text-accent hover:underline" href={`https://musicbrainz.org/artist/${v}`} target="_blank" rel="noreferrer noopener">
                      {v!.slice(0, 8)}…
                    </a>
                  ) : (
                    v
                  )}
                </dd>
              </div>
            ))}
        </dl>
        <LinksList links={d.links} entity="artists" id={d.artist.id} />
        {d.genres.length > 0 && (
          <Section title="Genre sources">
            <ul className="space-y-1 text-xs">
              {d.genres.map((g) => (
                <li key={g.id} className="flex items-center gap-2">
                  <Link to={`/genres/${g.id}`} dir="auto" className="w-32 truncate hover:underline">
                    {g.name}
                  </Link>
                  <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-white/10">
                    <span className="block h-full bg-accent" style={{ width: `${g.weight * 100}%` }} />
                  </span>
                  <span className="text-faint">{g.sources.map(providerLabel).join(", ")}</span>
                </li>
              ))}
            </ul>
          </Section>
        )}
      </div>
    </div>
  );
}
