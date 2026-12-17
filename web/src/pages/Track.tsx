import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowRightLeft,
  CloudDownload,
  Download,
  ExternalLink,
  Fingerprint,
  GitMerge,
  ListEnd,
  ListPlus,
  ListStart,
  MoreHorizontal,
  Music,
  Pencil,
  Pin,
  Play,
  Radio,
  Scissors,
  Search,
  Tags,
  Trash2,
} from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import type { SourceInfo, TrackDetail } from "@/api/types";
import { formatBitrate, formatBytes, formatDate, formatDuration, formatSampleRate, plural, providerLabel, relativeTime } from "@/lib/format";
import { playList, startRadio } from "@/lib/playback";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { useUi } from "@/stores/ui";
import { useDownloads } from "@/stores/downloads";
import { pin, unpin } from "@/offline/downloads";
import { setLoved, setRating } from "@/offline/actions";
import { TrackList } from "@/components/library/TrackList";
import { ArtistLinks } from "@/components/library/ArtistLinks";
import { QualityBadge } from "@/components/library/Badges";
import { GenreChips, LinksList, TagChips } from "@/components/library/Meta";
import { openMenuAt } from "@/components/ui/ContextMenu";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog, Dialog } from "@/components/ui/Dialog";
import { TextInput } from "@/components/ui/Inputs";
import { Badge, Cover, Empty, ErrorState, Loading, LoveButton, Rating, Section } from "@/components/ui/Misc";
import { MergeDialog } from "@/components/metadata/MergeDialog";
import { FindTrackDialog } from "@/components/remote/ResolveDialogs";
const toast = toastFor("library");

export function TrackPage() {
  const { id = "" } = useParams();
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.track(id), queryFn: () => api.tracks.get(id), enabled: !offline });
  if (offline) return <Empty icon={<Music className="size-10" />} title="Song details need a connection" />;
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  return <TrackView d={q.data} />;
}

function TrackView({ d }: { d: TrackDetail }) {
  const t = d.track;
  const navigate = useNavigate();
  const [dialog, setDialog] = useState<null | "merge" | "find" | "delete">(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [moving, setMoving] = useState<SourceInfo | null>(null);
  const [removing, setRemoving] = useState<SourceInfo | null>(null);
  const pinned = useDownloads((s) => s.pins.some((p) => p.entity_type === "track" && p.entity_id === t.id));
  const togglePin = () => void (pinned ? unpin("track", t.id) : pin("track", t.id));

  const refresh = () => invalidateEntities(["track", "album"]);
  const act = async (fn: () => Promise<unknown>, ok: string) => {
    try {
      await fn();
      refresh();
      toast.success(ok);
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };

  const more = (e: React.MouseEvent) =>
    openMenuAt(
      e,
      [
        { label: "Play next", icon: <ListStart className="size-4" />, onSelect: () => playList([t], "next", null) },
        { label: "Add to queue", icon: <ListEnd className="size-4" />, onSelect: () => playList([t], "end", null) },
        { label: "Add to playlist…", icon: <ListPlus className="size-4" />, onSelect: () => useUi.getState().openAddToPlaylist({ tracks: [t], remote: [] }) },
        { separator: true },
        pinned
          ? { label: "Remove download", icon: <CloudDownload className="size-4" />, onSelect: togglePin }
          : { label: "Download for offline", icon: <Download className="size-4" />, onSelect: togglePin },
        { label: "Edit metadata…", icon: <Pencil className="size-4" />, onSelect: () => useUi.getState().openEdit({ kind: "track", id: t.id }) },
        {
          label: "Edit tags…",
          icon: <Tags className="size-4" />,
          onSelect: () => useUi.getState().openTagEditor({ entity: "track", id: t.id, label: t.title, tags: d.tags.map((x) => x.name) }),
        },
        { label: "Find online…", icon: <Search className="size-4" />, onSelect: () => setDialog("find") },
        { label: "Merge duplicates into this…", icon: <GitMerge className="size-4" />, onSelect: () => setDialog("merge") },
        { separator: true },
        { label: "Delete from library…", danger: true, icon: <Trash2 className="size-4" />, onSelect: () => setDialog("delete") },
      ],
      t.title,
    );

  return (
    <div>
      <div className="mb-6 flex flex-col gap-6 sm:flex-row sm:items-end">
        <Link to={`/albums/${t.album_id}`} title={`Go to ${t.album_title}`} className="w-40 shrink-0 self-center rounded-lg transition hover:brightness-90 sm:w-48 sm:self-auto">
          <Cover hash={t.cover} alt={t.album_title} seed={t.album_id} size={512} className="w-full shadow-2xl shadow-black/50" />
        </Link>
        <div className="min-w-0 flex-1">
          <div className="mb-1 flex items-center gap-2 text-xs font-semibold text-white/80 uppercase">
            Song <QualityBadge q={t.quality} />
            {d.metadata_state !== "matched" && d.metadata_state !== "manual" && <Badge>{d.metadata_state}</Badge>}
          </div>
          <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
            {t.title}
          </h1>
          <div className="mt-2 text-sm">
            <ArtistLinks artists={t.artists} fallback={t.artist_credit} linkClassName="font-semibold hover:underline" />
            <span className="text-muted">
              {" · "}
              <Link to={`/albums/${t.album_id}`} dir="auto" className="hover:underline">
                {t.album_title}
              </Link>
              {t.year ? ` · ${t.year}` : ""} · {formatDuration(t.duration_ms)}
            </span>
          </div>
          <div className="mt-3 flex flex-wrap items-center gap-4">
            <Rating value={t.rating} onChange={(v) => void setRating("track", t.id, v)} />
            <LoveButton loved={t.loved} onChange={(v) => void setLoved("track", t.id, v)} />
            <span className="text-xs text-muted">
              {plural(d.stats.play_count, "play")}
              {d.stats.skip_count ? ` · ${plural(d.stats.skip_count, "skip")}` : ""}
              {d.stats.last_played_at ? ` · last ${relativeTime(d.stats.last_played_at)}` : ""}
            </span>
          </div>
        </div>
      </div>

      <div className="mb-6 flex flex-wrap gap-2">
        <Button variant="primary" size="lg" icon={<Play className="size-5 fill-current" />} onClick={() => playList([t], "now", null)}>
          Play
        </Button>
        <Button size="lg" icon={<ListEnd className="size-4" />} onClick={() => playList([t], "end", null)}>
          Add to queue
        </Button>
        <IconButton size="lg" label="Start radio" onClick={() => void startRadio([{ kind: "track", id: t.id }], {}, t.title)}>
          <Radio className="size-5" />
        </IconButton>
        <IconButton size="lg" label={pinned ? "Remove download" : "Download for offline"} active={pinned} onClick={togglePin}>
          {pinned ? <CloudDownload className="size-5 text-emerald-300" /> : <Download className="size-5" />}
        </IconButton>
        <IconButton size="lg" label="More" onClick={more}>
          <MoreHorizontal className="size-5" />
        </IconButton>
      </div>

      <div className="mb-6 space-y-2">
        <GenreChips genres={d.genres} />
        <TagChips tags={d.tags} target={{ entity: "track", id: t.id, label: t.title }} />
      </div>

      <Section
        title="Sources"
        tip="Playback uses the preferred source, otherwise the best quality."
        action={
          <div className="flex gap-2">
            {selected.size > 0 && selected.size < d.sources.length && (
              <Button
                size="sm"
                icon={<Scissors className="size-4" />}
                onClick={() =>
                  void act(async () => {
                    const r = await api.tracks.split(t.id, { source_ids: [...selected] });
                    setSelected(new Set());
                    return r;
                  }, "Split into a new song")
                }
              >
                Split {selected.size} off
              </Button>
            )}
            <Button size="sm" icon={<Search className="size-4" />} onClick={() => setDialog("find")}>
              Find more…
            </Button>
          </div>
        }
      >
        <div className="overflow-x-auto rounded-xl border border-line">
          <table className="w-full min-w-[720px] text-sm">
            <thead className="bg-white/4 text-left text-xs text-muted">
              <tr>
                <th className="w-8 p-2" />
                <th className="p-2 font-medium">Origin</th>
                <th className="p-2 font-medium">Format</th>
                <th className="p-2 font-medium">Quality</th>
                <th className="p-2 font-medium">Loudness</th>
                <th className="p-2 font-medium">Size</th>
                <th className="p-2 font-medium">Added</th>
                <th className="p-2" />
              </tr>
            </thead>
            <tbody>
              {d.sources.map((s) => (
                <tr key={s.id} className={cn("border-t border-line", s.preferred && "bg-accent-soft")}>
                  <td className="p-2">
                    <input
                      type="checkbox"
                      aria-label="Select source"
                      className="size-4 accent-[var(--jm-accent)]"
                      checked={selected.has(s.id)}
                      onChange={(e) => {
                        const n = new Set(selected);
                        if (e.target.checked) n.add(s.id);
                        else n.delete(s.id);
                        setSelected(n);
                      }}
                    />
                  </td>
                  <td className="p-2">
                    <div className="flex items-center gap-1.5">
                      {providerLabel(s.origin)}
                      {s.preferred && <Badge className="bg-accent text-accent-fg">preferred</Badge>}
                      {s.has_fingerprint && <Fingerprint className="size-3.5 text-muted" aria-label="Fingerprinted" />}
                    </div>
                    {s.original_path && (
                      <div dir="auto" className="max-w-64 truncate text-xs text-faint" title={s.original_path}>
                        {s.original_path}
                      </div>
                    )}
                  </td>
                  <td className="p-2 text-muted">
                    {[s.codec?.toUpperCase(), s.container, s.channels ? `${s.channels}ch` : null].filter(Boolean).join(" · ")}
                  </td>
                  <td className="p-2">
                    <span className="text-muted">
                      {[formatBitrate(s.bitrate), s.bit_depth ? `${s.bit_depth}-bit` : null, formatSampleRate(s.sample_rate)].filter(Boolean).join(" · ")}
                    </span>
                    <div className="text-[11px] text-faint">
                      {s.quality} · score {s.quality_score.toFixed(0)} · {formatDuration(s.duration_ms)}
                    </div>
                  </td>
                  <td className="p-2 text-xs text-muted">
                    {s.loudness_lufs !== null ? `${s.loudness_lufs.toFixed(1)} LUFS` : "—"}
                    {s.gain_db !== null ? ` (${s.gain_db > 0 ? "+" : ""}${s.gain_db.toFixed(1)} dB)` : ""}
                  </td>
                  <td className="p-2 text-xs text-muted">{s.kind === "remote" ? "stream" : formatBytes(s.size_bytes)}</td>
                  <td className="p-2 text-xs text-muted">{formatDate(s.added_at)}</td>
                  <td className="p-2">
                    <div className="flex justify-end gap-1">
                      {!s.preferred && (
                        <IconButton size="sm" label="Prefer this source" onClick={() => void act(() => api.sources.prefer(s.id), "Preferred source set")}>
                          <Pin className="size-4" />
                        </IconButton>
                      )}
                      {s.external_url && (
                        <a href={s.external_url} target="_blank" rel="noreferrer noopener" className="inline-flex size-7 items-center justify-center rounded-full text-muted hover:bg-white/10 hover:text-white" aria-label="Open source page">
                          <ExternalLink className="size-4" />
                        </a>
                      )}
                      <IconButton size="sm" label="Move to another song" onClick={() => setMoving(s)}>
                        <ArrowRightLeft className="size-4" />
                      </IconButton>
                      <IconButton size="sm" label="Delete source" onClick={() => setRemoving(s)}>
                        <Trash2 className="size-4" />
                      </IconButton>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Section>

      <div className="grid gap-x-6 lg:grid-cols-2">
        <Section title="Details">
          <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
            {(
              [
                ["Track", `${t.disc_number}-${t.track_number ?? "?"}${d.disc_title ? ` (${d.disc_title})` : ""}`],
                ["BPM", d.bpm],
                ["Key", d.musical_key],
                ["ISRC", d.isrc],
                ["Edition", d.edition],
                ["Recording", d.mb_recording_id],
                ["Added", formatDate(t.added_at)],
              ] as [string, string | number | null][]
            )
              .filter(([, v]) => v !== null && v !== "")
              .map(([k, v]) => (
                <div key={k} className="contents">
                  <dt className="text-muted">{k}</dt>
                  <dd className="min-w-0 truncate">
                    {k === "Recording" ? (
                      <a href={`https://musicbrainz.org/recording/${v}`} target="_blank" rel="noreferrer noopener" className="text-accent hover:underline">
                        {String(v).slice(0, 8)}…
                      </a>
                    ) : (
                      v
                    )}
                  </dd>
                </div>
              ))}
          </dl>
          <div className="mt-4">
            <LinksList links={d.links} entity="tracks" id={t.id} />
          </div>
        </Section>
        {d.lyrics && (
          <Section title="Lyrics">
            <p dir="auto" className="max-h-96 overflow-y-auto text-sm leading-relaxed whitespace-pre-line text-white/80">
              {d.lyrics}
            </p>
          </Section>
        )}
      </div>

      {d.other_appearances.length > 0 && (
        <Section title="Also appears on">
          <TrackList tracks={d.other_appearances} />
        </Section>
      )}

      <MergeDialog kind="track" id={t.id} label={t.title} open={dialog === "merge"} onClose={() => setDialog(null)} />
      <FindTrackDialog
        open={dialog === "find"}
        onClose={() => setDialog(null)}
        title={t.title}
        artist={t.artist_credit}
        album={t.album_title}
        durationMs={t.duration_ms}
        targetAlbumId={t.album_id}
      />
      <ConfirmDialog
        open={dialog === "delete"}
        onClose={() => setDialog(null)}
        title="Delete song?"
        message="The song and its sources are removed. Files not used elsewhere are deleted."
        confirmLabel="Delete"
        danger
        onConfirm={() =>
          void (async () => {
            try {
              await api.tracks.remove(t.id, true);
              invalidateEntities(["track", "album"]);
              navigate(`/albums/${t.album_id}`);
            } catch (e) {
              toast.error(errorMessage(e));
            }
          })()
        }
      />
      <ConfirmDialog
        open={!!removing}
        onClose={() => setRemoving(null)}
        title="Delete source?"
        message={removing ? `The ${providerLabel(removing.origin)} copy is removed${removing.kind === "file" ? " and its file deleted if unused" : ""}.` : ""}
        confirmLabel="Delete"
        danger
        onConfirm={() => removing && void act(() => api.sources.remove(removing.id), "Source deleted")}
      />
      {moving && <MoveSourceDialog source={moving} fromTrack={t.id} onClose={() => setMoving(null)} onMoved={refresh} />}
    </div>
  );
}

function MoveSourceDialog({ source, fromTrack, onClose, onMoved }: { source: SourceInfo; fromTrack: string; onClose: () => void; onMoved: () => void }) {
  const [q, setQ] = useState("");
  const results = useQuery({
    queryKey: ["move-source-search", q],
    queryFn: () => api.search.local({ q, types: "track", limit: 20 }),
    enabled: q.trim().length > 1,
  });
  return (
    <Dialog open onClose={onClose} title="Move source to another song" description={`${providerLabel(source.origin)} · ${source.codec ?? ""}`} size="lg">
      <TextInput autoFocus icon={<Search className="size-4" />} placeholder="Search songs…" value={q} onChange={(e) => setQ(e.target.value)} />
      <ul className="mt-3 max-h-[50vh] overflow-y-auto">
        {results.data?.tracks
          .filter((t) => t.id !== fromTrack)
          .map((t) => (
            <li key={t.id}>
              <button
                type="button"
                className="flex w-full items-center gap-3 rounded-lg px-2 py-1.5 text-left hover:bg-white/5"
                onClick={async () => {
                  try {
                    await api.sources.move(source.id, { track_id: t.id });
                    toast.success(`Moved to “${t.title}”`);
                    onMoved();
                    onClose();
                  } catch (e) {
                    toast.error(errorMessage(e));
                  }
                }}
              >
                <Cover hash={t.cover} alt="" size={64} className="size-9" rounded="rounded" />
                <span className="min-w-0 flex-1">
                  <span dir="auto" className="block truncate text-sm">
                    {t.title}
                  </span>
                  <span dir="auto" className="block truncate text-xs text-muted">
                    {t.artist_credit} · {t.album_title}
                  </span>
                </span>
                <span className="text-xs text-muted">{formatDuration(t.duration_ms)}</span>
              </button>
            </li>
          ))}
      </ul>
    </Dialog>
  );
}
