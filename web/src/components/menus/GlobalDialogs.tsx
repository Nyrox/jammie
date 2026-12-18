import { Empty } from "@/components/ui/Misc";
import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ListMusic, Plus, Search } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import { plural } from "@/lib/format";
import { addToPlaylist, createPlaylist, setTags } from "@/offline/actions";
import { useUi } from "@/stores/ui";
import { useOffline } from "@/stores/net";
import { db } from "@/offline/db";
import { ConfirmDialog, Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { TextInput } from "@/components/ui/Inputs";
import { Chip, Cover } from "@/components/ui/Misc";
import { EditDialog } from "@/components/metadata/EditDialog";
import { BulkTagDialog } from "./BulkTagDialog";
import type { PlaylistSummary, TagRef } from "@/api/types";
const toast = toastFor("library");

export function GlobalDialogs() {
  return (
    <>
      <AddToPlaylistDialog />
      <TagEditorDialog />
      <BulkTagDialog />
      <EditDialog />
      <GlobalConfirm />
    </>
  );
}

function GlobalConfirm() {
  const c = useUi((s) => s.confirm);
  // ConfirmDialog calls onConfirm then onClose synchronously, so this can't be state.
  const confirmed = useRef(false);
  if (!c) return null;
  return (
    <ConfirmDialog
      open
      title={c.title}
      message={c.message}
      confirmLabel={c.confirmLabel}
      danger={c.danger}
      onConfirm={() => {
        confirmed.current = true;
      }}
      onClose={() => {
        c.resolve(confirmed.current);
        confirmed.current = false;
        useUi.getState().setConfirm(null);
      }}
    />
  );
}

function AddToPlaylistDialog() {
  const target = useUi((s) => s.addToPlaylist);
  const close = () => useUi.getState().openAddToPlaylist(null);
  const offline = useOffline();
  const [filter, setFilter] = useState("");
  const [newName, setNewName] = useState("");
  const { data: online } = useQuery({
    queryKey: qk.playlists,
    queryFn: api.playlists.list,
    enabled: !!target && !offline,
  });
  const [local, setLocal] = useState<PlaylistSummary[]>([]);
  useEffect(() => {
    if (target && offline) void db.playlists.toArray().then((rows) => setLocal(rows.map((r) => r.data.playlist)));
  }, [target, offline]);
  const playlists = (offline ? local : online ?? []).filter((p) => p.kind === "manual");
  const shown = useMemo(
    () => playlists.filter((p) => p.name.toLowerCase().includes(filter.toLowerCase())),
    [playlists, filter],
  );
  if (!target) return null;
  const count = target.tracks.length + target.remote.length;

  const add = async (id: string, name: string) => {
    await addToPlaylist(id, target.tracks, target.remote);
    toast.success(`Added ${count === 1 ? "1 song" : `${count} songs`} to ${name}`);
    close();
  };

  return (
    <Dialog open onClose={close} title="Add to playlist" description={`${count} song${count === 1 ? "" : "s"}`} size="sm">
      <form
        className="mb-3 flex gap-2"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!newName.trim()) return;
          const id = await createPlaylist({ name: newName.trim(), track_ids: [] });
          await add(id, newName.trim());
        }}
      >
        <TextInput placeholder="New playlist name" value={newName} onChange={(e) => setNewName(e.target.value)} />
        <Button type="submit" variant="primary" icon={<Plus className="size-4" />} disabled={!newName.trim()}>
          Create
        </Button>
      </form>
      {playlists.length > 6 && (
        <TextInput
          className="mb-2"
          icon={<Search className="size-4" />}
          placeholder="Filter playlists"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
      )}
      <ul className="-mx-2">
        {shown.map((p) => (
          <li key={p.id}>
            <button
              type="button"
              className="flex w-full items-center gap-3 rounded-lg px-2 py-1.5 text-left hover:bg-white/8"
              onClick={() => void add(p.id, p.name)}
            >
              <Cover hash={p.cover ?? p.covers[0]} alt={p.name} size={64} className="size-10" icon={<ListMusic className="size-4" />} />
              <span className="min-w-0 flex-1">
                <span dir="auto" className="block truncate text-sm">
                  {p.name}
                </span>
                <span className="text-xs text-muted">{plural(p.track_count, "song")}</span>
              </span>
            </button>
          </li>
        ))}
        {shown.length === 0 && (
          <li>
            <Empty compact title="No playlists yet" />
          </li>
        )}
      </ul>
    </Dialog>
  );
}

function TagEditorDialog() {
  const target = useUi((s) => s.tagEditor);
  const close = () => useUi.getState().openTagEditor(null);
  const { data: allTags } = useQuery({ queryKey: qk.tags, queryFn: api.tags.list, enabled: !!target });
  const detailKey: readonly unknown[] =
    target?.entity === "album" ? qk.album(target.id) : target?.entity === "artist" ? qk.artist(target.id) : qk.track(target?.id ?? "");
  const { data: detail } = useQuery<{ tags: TagRef[] }>({
    queryKey: detailKey,
    queryFn: () =>
      target!.entity === "album"
        ? api.albums.get(target!.id)
        : target!.entity === "artist"
          ? api.artists.get(target!.id)
          : api.tracks.get(target!.id),
    enabled: !!target && target.tags.length === 0,
  });
  const [tags, setTagsState] = useState<string[]>([]);
  const [input, setInput] = useState("");
  useEffect(() => {
    if (!target) return;
    if (target.tags.length) setTagsState(target.tags);
    else if (detail) setTagsState(detail.tags.map((t) => t.name));
  }, [target, detail]);
  if (!target) return null;
  const suggestions = (allTags ?? [])
    .filter((t) => !tags.includes(t.name) && t.name.toLowerCase().includes(input.toLowerCase()))
    .slice(0, 12);
  const addTag = (name: string) => {
    const n = name.trim();
    if (n && !tags.includes(n)) setTagsState([...tags, n]);
    setInput("");
  };
  return (
    <Dialog
      open
      onClose={close}
      title="Tags"
      description={<span dir="auto">{target.label}</span>}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
          <Button
            variant="primary"
            onClick={async () => {
              await setTags(target.entity, target.id, tags);
              toast.success("Tags saved");
              close();
            }}
          >
            Save
          </Button>
        </>
      }
    >
      <div className="mb-3 flex min-h-8 flex-wrap gap-1.5">
        {tags.map((t) => (
          <Chip key={t} onRemove={() => setTagsState(tags.filter((x) => x !== t))} active>
            {t}
          </Chip>
        ))}
        {tags.length === 0 && <Empty compact title="No tags yet" />}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          addTag(input);
        }}
      >
        <TextInput placeholder="Add a tag and press Enter" value={input} onChange={(e) => setInput(e.target.value)} />
      </form>
      {suggestions.length > 0 && (
        <div className="mt-3 flex flex-wrap gap-1.5">
          {suggestions.map((t) => (
            <Chip key={t.id} color={t.color} onClick={() => addTag(t.name)}>
              {t.name}
            </Chip>
          ))}
        </div>
      )}
    </Dialog>
  );
}
