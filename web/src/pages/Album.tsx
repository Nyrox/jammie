import { SourceBadges } from "@/components/remote/RemoteItems";
import { deleteMessage } from "@/components/menus/menus";
import { normalizeTitle } from "@/lib/remoteGroup";
import { PlayCircle, ShuffleButton } from "@/components/library/ListControls";
import { useEffect, useMemo, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, CloudDownload, Download, FileArchive, GitMerge, ImageIcon, ListEnd, ListPlus, ListStart, MoreHorizontal, Pencil, Play, Radio, RefreshCw, ScanSearch, Search, Tags, Trash2, WifiOff } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import { albumZipUrl } from "@/api/urls";
import type { AlbumDetail, MissingTrack, QueueEntry, TrackSummary } from "@/api/types";
import { albumTypeLabel, formatDate, formatDuration, formatLongDuration, plural, relativeTime } from "@/lib/format";
import { withAlpha } from "@/lib/color";
import { cn } from "@/lib/utils";
import { albumTracks, playList, startRadio } from "@/lib/playback";
import { albumOrder, alignTracks, firstStreamable, useAlbumSources } from "@/lib/albumSources";
import { useOffline } from "@/stores/net";
import { entryFromRemote, entryFromTrack, usePlayer } from "@/stores/player";
import { useDownloads } from "@/stores/downloads";
import { useUi } from "@/stores/ui";
import { setLoved, setRating } from "@/offline/actions";
import { pin, unpin } from "@/offline/downloads";
import { offlineAlbum } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { AlbumCard } from "@/components/library/Cards";
import { TrackList } from "@/components/library/TrackList";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { useMenus } from "@/components/menus/menus";
import { ProviderBadges, QualityBadge } from "@/components/library/Badges";
import { GenreChips, LinksList, TagChips } from "@/components/library/Meta";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/Dialog";
import { Badge, Cover, Empty, ErrorState, HScroll, Loading, LoveButton, Rating, Section } from "@/components/ui/Misc";
import { IdentifyDialog } from "@/components/metadata/IdentifyDialog";
import { CoverPicker } from "@/components/metadata/CoverPicker";
import { MergeDialog } from "@/components/metadata/MergeDialog";
import { FindAlbumDialog, FindTrackDialog } from "@/components/remote/ResolveDialogs";
import { acquire } from "@/components/remote/acquire";
import { fromInteractive, isCoarsePointer } from "@/components/ui/hooks";
const toast = toastFor("library");

export function AlbumPage() {
  const { id = "" } = useParams();
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.album(id), queryFn: () => api.albums.get(id), enabled: !offline });
  const off = useLiveQuery(() => offlineAlbum(id), [id], offline);
  const data = offline ? off : q.data;
  if (!offline && q.isPending) return <Loading />;
  if (!offline && q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  if (offline && off === undefined) return <Loading />;
  if (!data) return <Empty icon={<WifiOff className="size-10" />} title="Album not available offline" />;
  return <AlbumView d={data} offline={offline} />;
}

function AlbumView({ d, offline }: { d: AlbumDetail; offline: boolean }) {
  const a = d.album;
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const [dialog, setDialog] = useState<null | "identify" | "cover" | "merge" | "find" | "delete">(null);
  const [missing, setMissing] = useState<MissingTrack | null>(null);
  const pinned = useDownloads((s) => s.pins.some((p) => p.entity_type === "album" && p.entity_id === a.id));
  const downloaded = useDownloads((s) => s.downloaded);
  const tracks = useMemo(() => albumTracks(d), [d]);
  const ctx = useMemo(() => ({ kind: "album", id: a.id }), [a.id]);
  const variousArtists = tracks.some((t) => t.artist_credit !== a.artist_credit);
  const downloadedCount = tracks.filter((t) => downloaded.has(t.id)).length;

  useEffect(() => {
    if (params.get("identify") === "1") {
      setDialog("identify");
      setParams((p) => {
        const n = new URLSearchParams(p);
        n.delete("identify");
        return n;
      }, { replace: true });
    }
  }, [params, setParams]);

  // Missing tracks play straight from a streaming source that has this album (no download).
  // Not identified (no MusicBrainz release): the tracklist comes from the best online copy.
  const identified = !!d.mb_release_id;
  const findStreams = !offline && (d.missing_tracks.length > 0 || !identified);
  const albumSources = useAlbumSources(
    { title: a.title, artist: a.artist_credit, year: a.year, trackCount: identified ? a.track_count + d.missing_tracks.length : null },
    findStreams,
  );
  const online = !identified ? (albumSources.sources[0]?.album.tracks ?? []) : [];
  const { missingTracks, orderedTracks } = useMemo(() => {
    if (identified || d.missing_tracks.length > 0 || online.length === 0) return { missingTracks: d.missing_tracks, orderedTracks: tracks };
    // Loosely: "Swimming Pools (Drank) (Extended Version)" is the album's "Swimming Pools (Drank)".
    const same = (x: string, y: string) => x === y || x.startsWith(`${y} `) || y.startsWith(`${x} `);
    const pos = online.map((t, i) => ({ title: normalizeTitle(t.title), disc: t.disc_number ?? 1, track: t.track_number ?? i + 1, t }));
    const used = new Set<number>();
    const placed = tracks.map((t) => {
      const n = normalizeTitle(t.title);
      const i = pos.findIndex((p, j) => !used.has(j) && same(n, p.title));
      if (i < 0) return t;
      used.add(i);
      return t.track_number == null ? { ...t, disc_number: pos[i].disc, track_number: pos[i].track } : t;
    });
    const missingTracks: MissingTrack[] = pos
      .filter((_, j) => !used.has(j))
      .map((p) => ({ disc_number: p.disc, track_number: p.track, title: p.t.title, duration_ms: p.t.duration_ms, mb_recording_id: null }));
    return { missingTracks, orderedTracks: placed };
  }, [identified, d.missing_tracks, online, tracks]);
  const missingStreams = useMemo(() => {
    const slots = missingTracks.map((m) => ({ title: m.title, disc: m.disc_number, track: m.track_number, durationMs: m.duration_ms }));
    const perSource = albumSources.sources.map((src) => alignTracks(slots, src.album.tracks));
    return missingTracks.map((_, i) => firstStreamable(perSource.map((aligned) => aligned[i])));
  }, [missingTracks, albumSources.sources]);
  // The whole album in disc/track order: library tracks, plus missing ones we can stream.
  const ordered = useMemo(() => albumOrder(orderedTracks, missingTracks, missingStreams), [orderedTracks, missingTracks, missingStreams]);
  const playFrom = (index: number, shuffle = false) => {
    const p = usePlayer.getState();
    if (ordered.length === tracks.length) return p.playTracks(ordered.map((o) => o.lib!), index, ctx, shuffle ? { shuffle: true } : undefined);
    p.rememberTracks(tracks);
    if (shuffle !== p.queue.shuffle) usePlayer.setState({ queue: { ...p.queue, shuffle } });
    const entries: QueueEntry[] = ordered.map((o) => (o.lib ? entryFromTrack(o.lib) : entryFromRemote(o.remote!)));
    p.playEntries(entries, shuffle ? Math.floor(Math.random() * entries.length) : index, ctx);
  };

  const menus = useMenus();
  const playAt = (t: TrackSummary) => playFrom(ordered.findIndex((o) => o.lib?.id === t.id));
  const enrich = async () => {
    try {
      await api.albums.enrich(a.id);
      toast.success("Refreshing metadata", { description: "MusicBrainz, cover art, genres and links." });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  const remove = async () => {
    try {
      await api.albums.remove(a.id, true);
      invalidateEntities(["album", "track", "artist"]);
      toast.success("Album deleted");
      navigate("/albums");
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  const more = (e: React.MouseEvent) =>
    openMenuAt(
      e,
      [
        { label: "Play next", icon: <ListStart className="size-4" />, disabled: !tracks.length, onSelect: () => playList(tracks, "next", ctx) },
        { label: "Add to queue", icon: <ListEnd className="size-4" />, disabled: !tracks.length, onSelect: () => playList(tracks, "end", ctx) },
        { label: "Add to playlist…", icon: <ListPlus className="size-4" />, disabled: !tracks.length, onSelect: () => useUi.getState().openAddToPlaylist({ tracks, remote: [] }) },
        { separator: true },
        { label: "Edit metadata…", icon: <Pencil className="size-4" />, disabled: offline, onSelect: () => useUi.getState().openEdit({ kind: "album", id: a.id }) },
        {
          label: "Edit tags…",
          icon: <Tags className="size-4" />,
          disabled: offline,
          onSelect: () => useUi.getState().openTagEditor({ entity: "album", id: a.id, label: a.title, tags: d.tags.map((t) => t.name) }),
        },
        { label: "Identify (MusicBrainz)…", icon: <ScanSearch className="size-4" />, disabled: offline, onSelect: () => setDialog("identify") },
        { label: "Change cover…", icon: <ImageIcon className="size-4" />, disabled: offline, onSelect: () => setDialog("cover") },
        { label: "Refresh metadata", icon: <RefreshCw className="size-4" />, disabled: offline, onSelect: () => void enrich() },
        { label: "Merge duplicates into this…", icon: <GitMerge className="size-4" />, disabled: offline, onSelect: () => setDialog("merge") },
        { separator: true },
        { label: "Find online…", icon: <Search className="size-4" />, disabled: offline, onSelect: () => setDialog("find") },
        { label: "Download as zip", icon: <FileArchive className="size-4" />, disabled: offline, onSelect: () => window.open(albumZipUrl(a.id), "_blank") },
        { separator: true },
        { label: "Delete album…", icon: <Trash2 className="size-4" />, danger: true, disabled: offline, onSelect: () => setDialog("delete") },
      ],
      a.title,
    );

  const bg = withAlpha(a.cover_color, 0.45);
  const discs = d.discs.filter((x) => x.tracks.length > 0);

  return (
    <div>
      <div
        className="-mx-4 -mt-4 mb-4 px-4 pt-6 pb-2 sm:mb-6 sm:pt-8 sm:pb-6 md:-mx-8 md:px-8"
        style={{ background: `linear-gradient(180deg, ${bg} 0%, transparent 100%)` }}
      >
        <div className="flex flex-col gap-6 sm:flex-row sm:items-end">
          <button
            type="button"
            disabled={offline}
            onClick={() => setDialog("cover")}
            onContextMenu={(e) => menus.album(e, a)}
            className="group relative w-48 shrink-0 self-center rounded-lg disabled:cursor-default disabled:opacity-100 sm:w-56 sm:self-auto"
            aria-label="Change cover"
            title={offline ? undefined : "Change cover"}
          >
            <Cover hash={a.cover} alt={a.title} seed={a.id} size={512} className="w-full shadow-2xl shadow-black/50" />
            {!offline && (
              <span className="absolute inset-0 hidden items-center justify-center rounded-lg bg-black/50 text-sm group-hover:flex">
                <ImageIcon className="mr-1.5 size-4" /> Change
              </span>
            )}
          </button>
          <div className="min-w-0 flex-1">
            <div className="mb-1 flex flex-wrap items-center gap-2 text-xs font-semibold tracking-wide text-white/80 uppercase">
              {albumTypeLabel(a.album_type)}
              {d.secondary_types.map((s) => (
                <Badge key={s}>{s}</Badge>
              ))}
              <QualityBadge q={a.quality} />
              <ProviderBadges providers={a.providers} />
              {(a.metadata_state === "review" || a.metadata_state === "unmatched") && (
                <button
                  type="button"
                  onClick={() => setDialog("identify")}
                  title="Identify this album on MusicBrainz"
                  className="inline-flex items-center gap-1 rounded bg-amber-400/15 px-1.5 py-0.5 text-[10px] text-amber-300 transition hover:bg-amber-400/25 hover:text-amber-200"
                >
                  <AlertTriangle className="size-3" /> {a.metadata_state === "review" ? "Needs review" : "Unmatched"}
                </button>
              )}
            </div>
            <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
              {a.title}
            </h1>
            <div className="mt-3 flex flex-wrap items-center gap-x-1 text-sm text-white/85">
              <ArtistLinks artists={a.artists} fallback={a.artist_credit} linkClassName="font-semibold hover:underline" />
              <span className="text-muted">
                {a.year ? ` · ${a.year}` : ""} · {plural(a.track_count, "song")} · {formatLongDuration(a.duration_ms)}
              </span>
            </div>
            <div className="mt-3 flex flex-wrap items-center gap-4">
              <Rating value={a.rating} onChange={(v) => void setRating("album", a.id, v)} />
              <LoveButton loved={a.loved} onChange={(v) => void setLoved("album", a.id, v)} />
              {d.stats.play_count > 0 && (
                <span className="text-xs text-muted">
                  {plural(d.stats.play_count, "play")} · last {relativeTime(d.stats.last_played_at)}
                </span>
              )}
            </div>
          </div>
        </div>
      </div>

      <div className="mb-6 flex flex-wrap items-center gap-2">
        <PlayCircle onClick={() => playFrom(0)} disabled={!ordered.length} />
        <ShuffleButton onClick={() => playFrom(0, true)} disabled={!ordered.length} />
        <IconButton label="Start radio" size="lg" disabled={offline} onClick={() => void startRadio([{ kind: "album", id: a.id }], {}, a.title)}>
          <Radio className="size-5" />
        </IconButton>
        <IconButton
          label={pinned ? `Remove download (${downloadedCount}/${tracks.length} downloaded)` : "Download for offline"}
          size="lg"
          active={pinned}
          onClick={() => void (pinned ? unpin("album", a.id) : pin("album", a.id))}
        >
          {pinned ? <CloudDownload className="size-5 text-emerald-300" /> : <Download className="size-5" />}
        </IconButton>
        <IconButton label="More" size="lg" onClick={more}>
          <MoreHorizontal className="size-5" />
        </IconButton>
        {pinned && downloadedCount < tracks.length && <span className="text-xs text-muted">Downloading {downloadedCount}/{tracks.length}…</span>}
      </div>

      {(d.genres.length > 0 || d.tags.length > 0 || !offline) && (
        <div className="mb-6 space-y-2">
          <GenreChips genres={d.genres} />
          {!offline && <TagChips tags={d.tags} target={{ entity: "album", id: a.id, label: a.title }} />}
        </div>
      )}

      {discs.map((disc) => (
        <div key={disc.number} className="mb-4">
          {discs.length > 1 && (
            <h3 className="mb-1 px-2 text-sm font-semibold text-muted">
              Disc {disc.number}
              {disc.title ? <span dir="auto"> — {disc.title}</span> : null}
            </h3>
          )}
          <TrackList
            tracks={disc.tracks}
            context={ctx}
            showCover={false}
            showAlbum={false}
            showNumber
            showArtist={variousArtists}
            onPlay={(i) => playAt(disc.tracks[i])}
          />
        </div>
      ))}
      {tracks.length === 0 && <Empty title="No songs" />}

      {missingTracks.length > 0 && !offline && (
        <Section
          title="Missing songs"
          subtitle={albumSources.pending ? "Searching…" : undefined}
          tip={
            missingStreams.some(Boolean)
              ? "On the album's tracklist but not in your library. They play straight from the source shown; download them to keep them."
              : "On the album's tracklist but not in your library."
          }
          action={
            <Button size="sm" icon={<Search className="size-4" />} onClick={() => setDialog("find")}>
              Complete album…
            </Button>
          }
        >
          <ul>
            {missingTracks.map((m, i) => {
              const stream = missingStreams[i];
              const play = stream ? () => playFrom(ordered.findIndex((o) => o.remote === stream)) : undefined;
              const menu = stream ? (e: React.MouseEvent) => menus.remote(e, [stream], () => void acquire(stream.provider, "track", stream.id, stream.title, a.id)) : undefined;
              return (
              <li
                key={`${m.disc_number}-${m.track_number}`}
                // Laid out like the album's library rows (TrackList), dimmed when nothing can play it.
                className={cn(
                  "group flex h-[60px] items-center gap-3 rounded-md px-1 text-[15px] select-none hover:bg-white/6 active:bg-white/8 sm:h-[52px] sm:pl-0 sm:text-sm",
                  !stream && "opacity-50",
                )}
                onDoubleClick={(e) => play && !fromInteractive(e) && play()}
                onClick={(e) => play && isCoarsePointer() && !fromInteractive(e) && play()}
                onContextMenu={menu}
              >
                <span style={{ width: `max(1rem, ${String(a.track_count + missingTracks.length).length + (d.discs.length > 1 ? 2 : 0)}ch)` }} className="hidden shrink-0 items-center justify-end text-muted tabular-nums sm:flex">
                  {stream ? (
                    <>
                      <span className="group-hover:hidden">
                        {d.discs.length > 1 ? `${m.disc_number}.` : ""}
                        {m.track_number}
                      </span>
                      <button type="button" aria-label={`Play ${m.title}`} onClick={play} className="hidden text-white group-hover:block hover:text-accent">
                        <Play className="size-4 fill-current" />
                      </button>
                    </>
                  ) : (
                    <>
                      {d.discs.length > 1 ? `${m.disc_number}.` : ""}
                      {m.track_number}
                    </>
                  )}
                </span>
                <div className="flex min-w-0 flex-1 items-center gap-2">
                  <span dir="auto" className="truncate font-medium">
                    {m.title}
                  </span>
                  {stream && <SourceBadges active={stream} />}
                </div>
                <IconButton size="sm" label="Find this song…" onClick={() => setMissing(m)} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 max-sm:hidden [@media(pointer:coarse)]:opacity-100">
                  <Search className="size-4" />
                </IconButton>
                <span className="hidden w-12 shrink-0 text-right text-xs text-muted tabular-nums sm:block">{formatDuration(m.duration_ms)}</span>
                {menu ? (
                  <IconButton size="sm" label="More actions" onClick={menu} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100">
                    <MoreHorizontal className="size-4" />
                  </IconButton>
                ) : (
                  <span className="w-7 shrink-0" />
                )}
              </li>
              );
            })}
          </ul>
        </Section>
      )}

      <AlbumInfo d={d} offline={offline} />

      {d.more_by_artist.length > 0 && (
        <Section
          title={
            a.artists[0]?.id ? (
              <>
                More by{" "}
                <Link to={`/artists/${a.artists[0].id}`} dir="auto" className="hover:underline">
                  {a.artists[0].name}
                </Link>
              </>
            ) : (
              `More by ${a.artist_credit}`
            )
          }
        >
          <HScroll>
            {d.more_by_artist.map((m) => (
              <div key={m.id} className="w-36 shrink-0 sm:w-44">
                <AlbumCard album={m} />
              </div>
            ))}
          </HScroll>
        </Section>
      )}

      {!offline && (
        <>
          <IdentifyDialog album={a} open={dialog === "identify"} onClose={() => setDialog(null)} />
          <CoverPicker albumId={a.id} open={dialog === "cover"} onClose={() => setDialog(null)} />
          <MergeDialog kind="album" id={a.id} label={a.title} open={dialog === "merge"} onClose={() => setDialog(null)} />
          <FindAlbumDialog
            open={dialog === "find"}
            onClose={() => setDialog(null)}
            title={a.title}
            artist={a.artist_credit}
            year={a.year}
            trackCount={a.track_count + missingTracks.length}
            targetAlbumId={a.id}
          />
          {missing && (
            <FindTrackDialog
              open
              onClose={() => setMissing(null)}
              title={missing.title}
              artist={a.artist_credit}
              album={a.title}
              durationMs={missing.duration_ms}
              targetAlbumId={a.id}
            />
          )}
          <ConfirmDialog
            open={dialog === "delete"}
            onClose={() => setDialog(null)}
            title="Delete album?"
            message={deleteMessage(`“${a.title}” and its ${plural(a.track_count, "song")}`)}
            confirmLabel="Delete"
            danger
            onConfirm={() => void remove()}
          />
        </>
      )}
    </div>
  );
}

function AlbumInfo({ d, offline }: { d: AlbumDetail; offline: boolean }) {
  const rows: [string, React.ReactNode][] = [];
  if (d.label) rows.push(["Label", <span dir="auto">{d.label}</span>]);
  if (d.catalog_number) rows.push(["Catalog #", d.catalog_number]);
  if (d.country) rows.push(["Country", d.country]);
  if (d.album.release_date)
    rows.push([
      "Released",
      /^\d{4}-\d{2}-\d{2}$/.test(d.album.release_date)
        ? new Date(`${d.album.release_date}T00:00:00`).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" })
        : d.album.release_date,
    ]);
  rows.push(["Added", formatDate(d.album.added_at)]);
  if (d.mb_release_id)
    rows.push([
      "MusicBrainz",
      <a href={`https://musicbrainz.org/release/${d.mb_release_id}`} target="_blank" rel="noreferrer noopener" className="text-accent hover:underline">
        {d.mb_release_id.slice(0, 8)}…
      </a>,
    ]);
  return (
    <div className="grid gap-x-6 lg:grid-cols-2">
      <Section title="Details">
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
          {rows.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-muted">{k}</dt>
              <dd className="min-w-0 truncate">{v}</dd>
            </div>
          ))}
        </dl>
        {d.comment && (
          <p dir="auto" className="mt-3 text-sm whitespace-pre-line text-white/70">
            {d.comment}
          </p>
        )}
      </Section>
      <div>
        {(d.links.length > 0 || !offline) && (
          <Section title="Links">
            <LinksList links={d.links} entity={offline ? undefined : "albums"} id={d.album.id} />
          </Section>
        )}
        {d.editions.length > 0 && (
          <Section title="Editions">
            <ul className="space-y-1 text-sm">
              {d.editions.map((e) => (
                <li key={e.mb_release_id} className="flex flex-wrap gap-x-2">
                  <a href={`https://musicbrainz.org/release/${e.mb_release_id}`} target="_blank" rel="noreferrer noopener" dir="auto" className="hover:underline">
                    {e.title ?? d.album.title}
                  </a>
                  <span className="text-muted">
                    {[e.disambiguation, e.date, e.country, e.format, e.track_count ? plural(e.track_count, "song") : null].filter(Boolean).join(" · ")}
                  </span>
                </li>
              ))}
            </ul>
          </Section>
        )}
      </div>
    </div>
  );
}
