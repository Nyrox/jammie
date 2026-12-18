import { openMenuAt } from "@/components/ui/ContextMenu";
import { useShowMore } from "@/components/ui/ShowMore";
import { PlayCircle, ShuffleButton } from "@/components/library/ListControls";
import { useState } from "react";
import { useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { MoreHorizontal, Pencil, Plus, Radio, Tags as TagsIcon, Trash2 } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import type { Tag } from "@/api/types";
import { hashColor } from "@/lib/color";
import { plural } from "@/lib/format";
import { playList, startRadio } from "@/lib/playback";
import { Link } from "react-router";
import { AlbumCard, ArtistCard, CardGrid } from "@/components/library/Cards";
import { TrackList } from "@/components/library/TrackList";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog, Dialog } from "@/components/ui/Dialog";
import { Field, TextInput } from "@/components/ui/Inputs";
import { Empty, ErrorState, Loading, PageHeader, Section } from "@/components/ui/Misc";
const toast = toastFor("library");

const SWATCHES = ["#f87171", "#fb923c", "#fbbf24", "#a3e635", "#34d399", "#22d3ee", "#60a5fa", "#a78bfa", "#f472b6", "#94a3b8"];

export function TagsPage() {
  const q = useQuery({ queryKey: qk.tags, queryFn: api.tags.list });
  const [creating, setCreating] = useState(false);
  return (
    <div>
      <PageHeader
        title="Tags"
        tip="Use them in filters (tag:name) and radios."
        actions={
          <IconButton label="New tag…" onClick={() => setCreating(true)}>
            <Plus className="size-[18px]" />
          </IconButton>
        }
      />
      {q.isPending && <Loading />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data?.length === 0 && (
        <Empty icon={<TagsIcon className="size-10" />} title="No tags yet" />
      )}
      <div className="grid grid-cols-[repeat(auto-fill,minmax(200px,1fr))] gap-3">
        {q.data?.map((t) => (
          <Link
            key={t.id}
            to={`/tags/${t.id}`}
            className="rounded-xl border border-line p-4 transition hover:border-white/30"
            style={{ background: `linear-gradient(135deg, ${(t.color ?? hashColor(t.name)) + "40"}, transparent)` }}
          >
            <div className="flex items-center gap-2">
              <span className="size-3 rounded-full" style={{ background: t.color ?? hashColor(t.name) }} />
              <span dir="auto" className="truncate font-semibold">
                {t.name}
              </span>
            </div>
            <div className="mt-1 text-xs text-muted">
              {[t.artist_count && plural(t.artist_count, "artist"), t.album_count && plural(t.album_count, "album"), t.track_count && plural(t.track_count, "song")]
                .filter(Boolean)
                .join(" · ") || "Unused"}
            </div>
          </Link>
        ))}
      </div>
      {creating && <TagDialog onClose={() => setCreating(false)} />}
    </div>
  );
}

function TagDialog({ tag, onClose }: { tag?: Tag; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(tag?.name ?? "");
  const [color, setColor] = useState(tag?.color ?? SWATCHES[7]);
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title={tag ? "Edit tag" : "New tag"}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!name.trim()}
            onClick={async () => {
              setBusy(true);
              try {
                if (tag) await api.tags.update(tag.id, { name: name.trim(), color });
                else await api.tags.create({ name: name.trim(), color });
                void qc.invalidateQueries({ queryKey: qk.tags });
                if (tag) invalidateEntities(["tag"]);
                onClose();
              } catch (e) {
                toast.error(errorMessage(e));
              } finally {
                setBusy(false);
              }
            }}
          >
            Save
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="Name">
          <TextInput value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Color">
          <div className="flex flex-wrap gap-2">
            {SWATCHES.map((c) => (
              <button
                key={c}
                type="button"
                aria-label={c}
                aria-pressed={c === color}
                onClick={() => setColor(c)}
                className="size-7 rounded-full ring-offset-2 ring-offset-surface-2 aria-pressed:ring-2 aria-pressed:ring-white"
                style={{ background: c }}
              />
            ))}
          </div>
        </Field>
      </div>
    </Dialog>
  );
}

export function TagPage() {
  const { id = "" } = useParams();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const q = useQuery({ queryKey: qk.tag(id), queryFn: () => api.tags.get(id) });
  const [editing, setEditing] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const moreSongs = useShowMore(q.data?.tracks.length ?? 0, 10);
  if (q.isPending) return <Loading />;
  if (q.isError) return <ErrorState error={q.error} retry={() => void q.refetch()} />;
  const d = q.data;
  const color = d.tag.color ?? hashColor(d.tag.name);
  const ctx = { kind: "tag", id: d.tag.id };
  return (
    <div>
      <div className="-mx-4 -mt-4 mb-6 px-4 pt-10 pb-8 md:-mx-8 md:px-8" style={{ background: `linear-gradient(180deg, ${color}55, transparent)` }}>
        <div className="text-xs font-semibold tracking-wide text-white/80 uppercase">Tag</div>
        <h1 dir="auto" className="text-3xl font-extrabold tracking-tight break-words sm:text-5xl">
          {d.tag.name}
        </h1>
        <div className="mt-4 flex flex-wrap items-center gap-2">
          <PlayCircle disabled={!d.tracks.length} onClick={() => playList(d.tracks, "now", ctx, 0, false)} />
          <ShuffleButton disabled={!d.tracks.length} onClick={() => playList(d.tracks, "now", ctx, 0, true)} />
          <IconButton size="lg" label="Start radio" onClick={() => void startRadio([{ kind: "tag", id: d.tag.id }], {}, d.tag.name)}>
            <Radio className="size-5" />
          </IconButton>
          <IconButton
            size="lg"
            label="More"
            onClick={(e) =>
              openMenuAt(
                e,
                [
                  { label: "Edit tag…", icon: <Pencil className="size-4" />, onSelect: () => setEditing(true) },
                  { separator: true },
                  { label: "Delete tag…", danger: true, icon: <Trash2 className="size-4" />, onSelect: () => setDeleting(true) },
                ],
                d.tag.name,
              )
            }
          >
            <MoreHorizontal className="size-5" />
          </IconButton>
        </div>
      </div>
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
      {d.tracks.length > 0 && (
        <Section title="Songs" action={<PlayCircle size="sm" label="Play all" onClick={() => playList(d.tracks, "now", ctx, 0, false)} />}>
          <TrackList tracks={d.tracks.slice(0, moreSongs.limit)} context={{ kind: "tag", id: d.tag.id }} />
          {moreSongs.control}
        </Section>
      )}
      {d.artists.length + d.albums.length + d.tracks.length === 0 && <Empty compact title="Nothing tagged yet" />}
      {editing && <TagDialog tag={d.tag} onClose={() => setEditing(false)} />}
      <ConfirmDialog
        open={deleting}
        onClose={() => setDeleting(false)}
        title="Delete tag?"
        message={`“${d.tag.name}” is removed from everything it's attached to.`}
        confirmLabel="Delete"
        danger
        onConfirm={async () => {
          try {
            await api.tags.remove(d.tag.id);
            void qc.invalidateQueries({ queryKey: qk.tags });
            invalidateEntities(["tag", "artist", "album", "track"]);
            navigate("/tags");
          } catch (e) {
            toast.error(errorMessage(e));
          }
        }}
      />
    </div>
  );
}
