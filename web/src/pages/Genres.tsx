import { openMenuAt } from "@/components/ui/ContextMenu";
import { FilterBox, PlayCircle, ShuffleButton } from "@/components/library/ListControls";
import { useMemo, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, Eye, EyeOff, MoreHorizontal, Pencil, Plus, Radio, Shapes } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { GenreDetail, GenreNode } from "@/api/types";
import { hashColor } from "@/lib/color";
import { plural } from "@/lib/format";
import { playList, playRemote, startRadio } from "@/lib/playback";
import { quoteValue } from "@/lib/query";
import { cn } from "@/lib/utils";
import { AlbumCard, ArtistCard, CardGrid } from "@/components/library/Cards";
import { TrackList } from "@/components/library/TrackList";
import { Button, IconButton } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Field, Select, TextArea, TextInput } from "@/components/ui/Inputs";
import { ShowMoreButton, useShowMore } from "@/components/ui/ShowMore";
import { RemoteTrackRow } from "@/components/remote/RemoteItems";
import { Chip, Empty, ErrorState, Loading, PageHeader, Section, SeeAll } from "@/components/ui/Misc";
const toast = toastFor("library");

interface TreeNode {
  g: GenreNode;
  children: TreeNode[];
  total: number;
}

function buildTree(list: GenreNode[]): TreeNode[] {
  const nodes = new Map<string, TreeNode>(list.map((g) => [g.id, { g, children: [], total: g.track_count }]));
  const roots: TreeNode[] = [];
  for (const n of nodes.values()) {
    const parent = n.g.parent_id ? nodes.get(n.g.parent_id) : undefined;
    if (parent) parent.children.push(n);
    else roots.push(n);
  }
  const sort = (arr: TreeNode[]) => {
    arr.sort((a, b) => b.g.album_count - a.g.album_count || a.g.name.localeCompare(b.g.name));
    arr.forEach((n) => sort(n.children));
  };
  sort(roots);
  return roots;
}

export function GenresPage() {
  const q = useQuery({ queryKey: qk.genres, queryFn: api.genres.list, staleTime: 5 * 60_000 });
  const [filter, setFilter] = useState("");
  const [creating, setCreating] = useState(false);
  const [hideEmpty, setHideEmpty] = useState(true);
  const tree = useMemo(() => buildTree(q.data ?? []), [q.data]);
  const flat = useMemo(() => {
    const f = filter.trim().toLocaleLowerCase();
    if (!f) return null;
    return (q.data ?? []).filter((g) => g.name.toLocaleLowerCase().includes(f)).sort((a, b) => b.album_count - a.album_count);
  }, [q.data, filter]);

  return (
    <div>
      <PageHeader
        title="Genres"
        subtitle={q.data ? plural(q.data.length, "genre") : undefined}
        actions={
          <>
            <FilterBox collapsible syntax={false} value={filter} onChange={setFilter} placeholder="Filter genres…" />
            <IconButton label={hideEmpty ? "Show genres without albums" : "Hide genres without albums"} aria-pressed={!hideEmpty} active={!hideEmpty} onClick={() => setHideEmpty(!hideEmpty)}>
              {hideEmpty ? <EyeOff className="size-[18px]" /> : <Eye className="size-[18px]" />}
            </IconButton>
            <IconButton label="New genre…" onClick={() => setCreating(true)}>
              <Plus className="size-[18px]" />
            </IconButton>
          </>
        }
      />
      {q.isPending && <Loading />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data?.length === 0 && <Empty icon={<Shapes className="size-10" />} title="No genres yet" />}
      {flat ? (
        <div className="flex flex-wrap gap-2">
          {flat.map((g) => (
            <Chip key={g.id} to={`/genres/${g.id}`} color={hashColor(g.name)}>
              {g.name} <span className="text-faint">{g.album_count}</span>
            </Chip>
          ))}
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
          {tree
            .filter((n) => !hideEmpty || n.g.album_count > 0 || n.children.length > 0)
            .map((n) => (
              <GenreRoot key={n.g.id} n={n} hideEmpty={hideEmpty} />
            ))}
        </div>
      )}
      <GenreEditDialog open={creating} onClose={() => setCreating(false)} genres={q.data ?? []} />
    </div>
  );
}

function GenreRoot({ n, hideEmpty }: { n: TreeNode; hideEmpty: boolean }) {
  const color = hashColor(n.g.name);
  return (
    <div className="overflow-hidden rounded-xl border border-line bg-surface">
      <Link to={`/genres/${n.g.id}`} className="block px-4 py-3" style={{ background: `linear-gradient(90deg, ${color}55, transparent)` }}>
        <div dir="auto" className="text-lg font-bold">
          {n.g.name}
        </div>
        <div className="text-xs text-white/70">
          {plural(n.g.artist_count, "artist")} · {plural(n.g.album_count, "album")}
        </div>
      </Link>
      {n.children.length > 0 && (
        <ul className="px-2 pb-2">
          {n.children
            .filter((c) => !hideEmpty || c.g.album_count > 0 || c.children.length > 0)
            .map((c) => (
              <GenreBranch key={c.g.id} n={c} depth={0} hideEmpty={hideEmpty} />
            ))}
        </ul>
      )}
    </div>
  );
}

function GenreBranch({ n, depth, hideEmpty }: { n: TreeNode; depth: number; hideEmpty: boolean }) {
  const [open, setOpen] = useState(false);
  const kids = n.children.filter((c) => !hideEmpty || c.g.album_count > 0 || c.children.length > 0);
  return (
    <li>
      <div className="flex items-center gap-1 rounded-md py-0.5 hover:bg-white/5" style={{ paddingLeft: depth * 14 }}>
        {kids.length > 0 ? (
          <button type="button" aria-label={open ? "Collapse" : "Expand"} aria-expanded={open} onClick={() => setOpen(!open)} className="p-1 text-muted hover:text-white">
            {open ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />}
          </button>
        ) : (
          <span className="w-5.5" />
        )}
        <Link to={`/genres/${n.g.id}`} dir="auto" className="min-w-0 flex-1 truncate text-sm hover:underline">
          {n.g.name}
        </Link>
        <span className="pr-2 text-xs text-faint tabular-nums">{n.g.album_count}</span>
      </div>
      {open && kids.length > 0 && (
        <ul>
          {kids.map((c) => (
            <GenreBranch key={c.g.id} n={c} depth={depth + 1} hideEmpty={hideEmpty} />
          ))}
        </ul>
      )}
    </li>
  );
}

function GenreEditDialog({ open, onClose, genres, genre }: { open: boolean; onClose: () => void; genres: GenreNode[]; genre?: GenreDetail }) {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState(genre?.genre.name ?? "");
  const [parent, setParent] = useState(genre?.genre.parent_id ?? "");
  const [description, setDescription] = useState(genre?.description ?? "");
  const [busy, setBusy] = useState(false);
  const sorted = useMemo(() => [...genres].sort((a, b) => a.name.localeCompare(b.name)), [genres]);
  const save = async () => {
    setBusy(true);
    try {
      if (genre) {
        await api.genres.update(genre.genre.id, { name, parent_id: parent, description });
        void qc.invalidateQueries({ queryKey: qk.genre(genre.genre.id) });
      } else {
        const g = await api.genres.create({ name, ...(parent ? { parent_id: parent } : {}) });
        navigate(`/genres/${g.id}`);
      }
      void qc.invalidateQueries({ queryKey: qk.genres });
      toast.success("Saved");
      onClose();
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={genre ? "Edit genre" : "New genre"}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" loading={busy} disabled={!name.trim()} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="Name">
          <TextInput value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Parent genre">
          <Select value={parent} onChange={(e) => setParent(e.target.value)}>
            <option value="">— none (root) —</option>
            {sorted
              .filter((g) => g.id !== genre?.genre.id)
              .map((g) => (
                <option key={g.id} value={g.id}>
                  {g.name}
                </option>
              ))}
          </Select>
        </Field>
        {genre && (
          <Field label="Description">
            <TextArea rows={4} value={description} onChange={(e) => setDescription(e.target.value)} />
          </Field>
        )}
      </div>
    </Dialog>
  );
}

export function GenrePage() {
  const { id = "" } = useParams();
  const q = useQuery({ queryKey: qk.genre(id), queryFn: () => api.genres.get(id) });
  const all = useQuery({ queryKey: qk.genres, queryFn: api.genres.list, staleTime: 5 * 60_000 });
  const [editing, setEditing] = useState(false);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const d = q.data;
  const color = hashColor(d.genre.name);
  const ctx = { kind: "genre", id: d.genre.id };
  return (
    <div>
      <div className="-mx-4 -mt-4 mb-6 px-4 pt-10 pb-8 md:-mx-8 md:px-8" style={{ background: `linear-gradient(180deg, ${color}66, transparent)` }}>
        <nav className="mb-2 flex flex-wrap items-center gap-1 text-xs text-white/70" aria-label="Genre ancestors">
          <Link to="/genres" className="hover:underline">
            Genres
          </Link>
          {d.ancestors.map((a) => (
            <span key={a.id} className="flex items-center gap-1">
              <ChevronRight className="size-3" />
              <Link to={`/genres/${a.id}`} className="hover:underline">
                {a.name}
              </Link>
            </span>
          ))}
        </nav>
        <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
          {d.genre.name}
        </h1>
        <p className="mt-2 text-sm text-white/80">
          {plural(d.genre.artist_count, "artist")} · {plural(d.genre.album_count, "album")} · {plural(d.genre.track_count, "song")}
        </p>
        {d.description && (
          <p dir="auto" className="mt-3 max-w-3xl text-sm text-white/80">
            {d.description}
          </p>
        )}
        <div className="mt-4 flex flex-wrap items-center gap-2">
          <PlayCircle disabled={!d.top_tracks.length} onClick={() => playList(d.top_tracks, "now", ctx, 0, false)} />
          <ShuffleButton disabled={!d.top_tracks.length} onClick={() => playList(d.top_tracks, "now", ctx, 0, true)} />
          <IconButton size="lg" label="Start radio" onClick={() => void startRadio([{ kind: "genre", id: d.genre.id }], {}, d.genre.name)}>
            <Radio className="size-5" />
          </IconButton>
          <IconButton size="lg" label="More" onClick={(e) => openMenuAt(e, [{ label: "Edit genre…", icon: <Pencil className="size-4" />, onSelect: () => setEditing(true) }], d.genre.name)}>
            <MoreHorizontal className="size-5" />
          </IconButton>
        </div>
      </div>

      {(d.children.length > 0 || d.related.length > 0) && (
        <div className="mb-8 space-y-3">
          {d.children.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="mr-1 text-xs text-muted uppercase">Subgenres</span>
              {d.children.map((c) => (
                <Chip key={c.id} to={`/genres/${c.id}`}>
                  {c.name} <span className="text-faint">{c.album_count}</span>
                </Chip>
              ))}
            </div>
          )}
          {d.related.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="mr-1 text-xs text-muted uppercase">Related</span>
              {d.related.map((r) => (
                <Chip key={r.id} to={`/genres/${r.id}`} className={cn(r.weight > 0.5 && "border-white/30")}>
                  {r.name}
                </Chip>
              ))}
            </div>
          )}
        </div>
      )}

      <GenreTopSongs d={d} />
      <GenreOnlineSongs id={d.genre.id} />
      {d.top_albums.length > 0 && (
        <Section title="Albums" action={<SeeAll to={`/albums?q=${encodeURIComponent(`genre:${quoteValue(d.genre.name)}`)}`} />}>
          <CardGrid>
            {d.top_albums.map((a) => (
              <AlbumCard key={a.id} album={a} />
            ))}
          </CardGrid>
        </Section>
      )}
      {d.top_artists.length > 0 && (
        <Section title="Artists">
          <CardGrid size="sm">
            {d.top_artists.map((a) => (
              <ArtistCard key={a.id} artist={a} />
            ))}
          </CardGrid>
        </Section>
      )}
      {d.top_tracks.length + d.top_albums.length + d.top_artists.length === 0 && <Empty icon={<Shapes className="size-10" />} title="Nothing in this genre yet" />}
      {editing && <GenreEditDialog open onClose={() => setEditing(false)} genres={all.data ?? []} genre={d} />}
    </div>
  );
}

/** The genre's most played songs in the library. */
function GenreTopSongs({ d }: { d: GenreDetail }) {
  const more = useShowMore(d.top_tracks.length, 10);
  if (d.top_tracks.length === 0) return null;
  return (
    <Section title="Top songs" action={<PlayCircle size="sm" label="Play all" onClick={() => playList(d.top_tracks, "now", { kind: "genre", id: d.genre.id }, 0, false)} />}>
      <TrackList tracks={d.top_tracks.slice(0, more.limit)} context={{ kind: "genre", id: d.genre.id }} />
      {more.control}
    </Section>
  );
}

/** The genre's most played songs online (Last.fm's chart), owned ones marked. */
function GenreOnlineSongs({ id }: { id: string }) {
  const [shown, setShown] = useState(10);
  // Ten more than shown, so "Show more" only appears when there are more (at most 60).
  const want = Math.min(60, shown + 10);
  const q = useQuery({
    queryKey: ["remote", "genre-online", id, want],
    queryFn: () => api.genres.online(id, want),
    staleTime: 30 * 60_000,
    placeholderData: (prev) => prev,
  });
  const tracks = q.data ?? [];
  if (q.isPending)
    return (
      <Section title="Popular online">
        <Loading compact />
      </Section>
    );
  if (tracks.length === 0) return null;
  return (
    <Section title="Popular online" action={<PlayCircle size="sm" label="Play all" onClick={() => playRemote(tracks, "now")} />}>
      {tracks.slice(0, shown).map((t, i) => (
        <RemoteTrackRow key={`${t.provider}:${t.id}`} t={t} index={i} list={tracks} />
      ))}
      {tracks.length > shown && <ShowMoreButton loading={q.isFetching} onClick={() => setShown(shown + 10)} />}
    </Section>
  );
}
