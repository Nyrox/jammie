import { Empty } from "@/components/ui/Misc";
import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { GitMerge, Search } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities } from "@/api/queryClient";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { Checkbox, TextInput } from "@/components/ui/Inputs";
import { ArtistImage, Cover, Loading } from "@/components/ui/Misc";
import { formatDuration } from "@/lib/format";
const toast = toastFor("library");

type Kind = "artist" | "album" | "track";
interface Candidate {
  id: string;
  label: string;
  sub: string;
  image: string | null;
}

/** Merge other entities *into* the given one (`POST /{kind}s/{id}/merge`). */
export function MergeDialog({
  kind,
  id,
  label,
  open,
  onClose,
  onMerged,
}: {
  kind: Kind;
  id: string;
  label: string;
  open: boolean;
  onClose: () => void;
  onMerged?: () => void;
}) {
  const [q, setQ] = useState(label);
  const [debounced, setDebounced] = useState(label);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(q), 250);
    return () => clearTimeout(t);
  }, [q]);
  useEffect(() => {
    if (open) {
      setQ(label);
      setPicked(new Set());
    }
  }, [open, label]);

  const { data, isFetching } = useQuery({
    queryKey: ["merge-search", kind, debounced],
    queryFn: () => api.search.local({ q: debounced, types: kind, limit: 30 }),
    enabled: open && debounced.trim().length > 0,
  });
  const items: Candidate[] = !data
    ? []
    : kind === "artist"
      ? data.artists.map((a) => ({ id: a.id, label: a.name, sub: `${a.album_count} albums${a.disambiguation ? ` · ${a.disambiguation}` : ""}`, image: a.image }))
      : kind === "album"
        ? data.albums.map((a) => ({ id: a.id, label: a.title, sub: `${a.artist_credit}${a.year ? ` · ${a.year}` : ""} · ${a.track_count} songs`, image: a.cover }))
        : data.tracks.map((t) => ({ id: t.id, label: t.title, sub: `${t.artist_credit} · ${t.album_title} · ${formatDuration(t.duration_ms)}`, image: t.cover }));
  const others = items.filter((c) => c.id !== id);

  const merge = async () => {
    setBusy(true);
    try {
      const ids = [...picked];
      if (kind === "artist") await api.artists.merge(id, { ids });
      else if (kind === "album") await api.albums.merge(id, { ids });
      else await api.tracks.merge(id, { ids });
      invalidateEntities(["artist", "album", "track"]);
      toast.success(`Merged ${ids.length} into “${label}”`);
      onMerged?.();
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
      size="lg"
      title={`Merge into “${label}”`}
      description={`The selected ${kind}s are merged into this one: their sources, plays, ratings and tags move here and they disappear.`}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" icon={<GitMerge className="size-4" />} disabled={picked.size === 0} loading={busy} onClick={() => void merge()}>
            Merge {picked.size || ""}
          </Button>
        </>
      }
    >
      <TextInput icon={<Search className="size-4" />} value={q} onChange={(e) => setQ(e.target.value)} placeholder={`Search ${kind}s…`} aria-label="Search" />
      <div className="mt-3 max-h-[50vh] space-y-1 overflow-y-auto">
        {isFetching && !data && <Loading />}
        {others.map((c) => (
          <div key={c.id} className="flex items-center gap-3 rounded-lg px-2 py-1.5 hover:bg-white/5">
            <Checkbox
              checked={picked.has(c.id)}
              onChange={(v) => {
                const n = new Set(picked);
                if (v) n.add(c.id);
                else n.delete(c.id);
                setPicked(n);
              }}
              label=""
            />
            {kind === "artist" ? (
              <ArtistImage hash={c.image} name={c.label} size={64} className="size-9" />
            ) : (
              <Cover hash={c.image} alt={c.label} size={64} className="size-9" rounded="rounded" />
            )}
            <div className="min-w-0 flex-1">
              <div dir="auto" className="truncate text-sm">
                {c.label}
              </div>
              <div dir="auto" className="truncate text-xs text-muted">
                {c.sub}
              </div>
            </div>
          </div>
        ))}
        {data && others.length === 0 && <Empty compact title={`No other ${kind}s match`} />}
      </div>
    </Dialog>
  );
}
