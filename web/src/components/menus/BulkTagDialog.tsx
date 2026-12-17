import { useState } from "react";
import { create } from "zustand";
import { useQuery } from "@tanstack/react-query";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { qk } from "@/api/queryClient";
import type { TrackSummary } from "@/api/types";
import { setTags } from "@/offline/actions";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { TextInput } from "@/components/ui/Inputs";
import { Chip } from "@/components/ui/Misc";
const toast = toastFor("library");

const useBulkTags = create<{ tracks: TrackSummary[] | null }>(() => ({ tracks: null }));

/** "Edit tags…" for several songs: the tags picked are added to each of them. */
export function openBulkTags(tracks: TrackSummary[]): void {
  useBulkTags.setState({ tracks });
}

export function BulkTagDialog() {
  const tracks = useBulkTags((s) => s.tracks);
  if (!tracks) return null;
  return <BulkTagBody key={tracks.map((t) => t.id).join(",")} tracks={tracks} />;
}

function BulkTagBody({ tracks }: { tracks: TrackSummary[] }) {
  const close = () => useBulkTags.setState({ tracks: null });
  const { data: allTags } = useQuery({ queryKey: qk.tags, queryFn: api.tags.list });
  const [tags, setTagList] = useState<string[]>([]);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const suggestions = (allTags ?? []).filter((t) => !tags.includes(t.name) && t.name.toLowerCase().includes(input.toLowerCase())).slice(0, 12);
  const addTag = (name: string) => {
    const n = name.trim();
    if (n && !tags.includes(n)) setTagList([...tags, n]);
    setInput("");
  };
  const save = async () => {
    setBusy(true);
    // Each song keeps its own tags; the new ones are added to them.
    const results = await Promise.allSettled(
      tracks.map(async (t) => {
        const current = (await api.tracks.get(t.id)).tags.map((x) => x.name);
        const next = [...current, ...tags.filter((x) => !current.includes(x))];
        if (next.length !== current.length) await setTags("track", t.id, next);
      }),
    );
    setBusy(false);
    const failed = results.filter((r) => r.status === "rejected").length;
    if (failed) toast.error(`Tagged ${tracks.length - failed} songs, ${failed} failed`);
    else toast.success(`Tagged ${tracks.length} songs`);
    close();
  };
  return (
    <Dialog
      open
      onClose={close}
      title="Add tags"
      description={`${tracks.length} songs`}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" loading={busy} disabled={!tags.length} onClick={() => void save()}>
            Add
          </Button>
        </>
      }
    >
      <div className="mb-3 flex min-h-8 flex-wrap gap-1.5">
        {tags.map((t) => (
          <Chip key={t} onRemove={() => setTagList(tags.filter((x) => x !== t))} active>
            {t}
          </Chip>
        ))}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          addTag(input);
        }}
      >
        <TextInput autoFocus placeholder="Tag name" value={input} onChange={(e) => setInput(e.target.value)} />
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
