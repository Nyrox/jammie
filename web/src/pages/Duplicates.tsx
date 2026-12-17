import { useState } from "react";
import { Link } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { CheckCircle2, Copy, EyeOff, GitMerge } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import type { DuplicateGroup } from "@/api/types";
import { cn } from "@/lib/utils";
import { useOffline } from "@/stores/net";
import { Button } from "@/components/ui/Button";
import { ArtistImage, Badge, Cover, Empty, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";
const toast = toastFor("library");

const HIDDEN = "jammie-dismissed-duplicates";
const groupKey = (g: DuplicateGroup) => `${g.kind}:${g.items.map((i) => i.id).sort().join(",")}`;

function hidden(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(HIDDEN) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

export function DuplicatesPage() {
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.duplicates, queryFn: api.library.duplicates, enabled: !offline });
  const [dismissed, setDismissed] = useState(hidden);
  if (offline) return <Empty icon={<Copy className="size-10" />} title="Duplicates need a connection" />;
  const groups = (q.data ?? []).filter((g) => !dismissed.has(groupKey(g)));
  const dismiss = (g: DuplicateGroup) => {
    const n = new Set(dismissed).add(groupKey(g));
    localStorage.setItem(HIDDEN, JSON.stringify([...n]));
    setDismissed(n);
  };
  return (
    <div>
      <PageHeader title="Duplicates" tip="Merging keeps every source, play and rating." />
      {q.isPending && <Loading />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data && groups.length === 0 && <Empty icon={<CheckCircle2 className="size-10 text-emerald-400" />} title="No duplicates found" />}
      <ul className="space-y-3">
        {groups.map((g) => (
          <DuplicateCard key={groupKey(g)} g={g} onDone={() => void q.refetch()} onDismiss={() => dismiss(g)} />
        ))}
      </ul>
    </div>
  );
}

function DuplicateCard({ g, onDone, onDismiss }: { g: DuplicateGroup; onDone: () => void; onDismiss: () => void }) {
  const [keep, setKeep] = useState(() => [...g.items].sort((a, b) => b.source_count - a.source_count)[0].id);
  const [busy, setBusy] = useState(false);
  const path = g.kind === "artist" ? "artists" : g.kind === "album" ? "albums" : "tracks";
  const merge = async () => {
    setBusy(true);
    const ids = g.items.filter((i) => i.id !== keep).map((i) => i.id);
    try {
      if (g.kind === "artist") await api.artists.merge(keep, { ids });
      else if (g.kind === "album") await api.albums.merge(keep, { ids });
      else await api.tracks.merge(keep, { ids });
      invalidateEntities(["artist", "album", "track"]);
      toast.success("Merged");
      onDone();
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <li className="rounded-xl border border-line bg-surface p-3">
      <div className="mb-2 flex items-center gap-2 text-xs text-muted">
        <Badge>{g.kind}</Badge>
        <span className="flex-1">{g.reason}</span>
        <span>{Math.round(g.score * 100)}% similar</span>
      </div>
      <div role="radiogroup" aria-label="Keep which" className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
        {g.items.map((it) => (
          <label
            key={it.id}
            className={cn("flex cursor-pointer items-center gap-3 rounded-lg border p-2", keep === it.id ? "border-accent bg-accent-soft" : "border-line hover:bg-white/5")}
          >
            <input type="radio" name={groupKey(g)} checked={keep === it.id} onChange={() => setKeep(it.id)} className="accent-[var(--jm-accent)]" />
            {g.kind === "artist" ? (
              <ArtistImage hash={it.cover} name={it.label} size={64} className="size-10" />
            ) : (
              <Cover hash={it.cover} alt="" seed={it.id} size={64} className="size-10" rounded="rounded" />
            )}
            <span className="min-w-0 flex-1">
              <Link to={`/${path}/${it.id}`} dir="auto" className="block truncate text-sm hover:underline" onClick={(e) => e.stopPropagation()}>
                {it.label}
              </Link>
              <span dir="auto" className="block truncate text-xs text-muted">
                {it.sublabel}
                {it.sublabel ? " · " : ""}
                {it.source_count} source{it.source_count === 1 ? "" : "s"}
              </span>
            </span>
            {keep === it.id && <span className="text-[10px] font-semibold text-accent uppercase">keep</span>}
          </label>
        ))}
      </div>
      <div className="mt-3 flex justify-end gap-2">
        <Button size="sm" variant="ghost" icon={<EyeOff className="size-4" />} onClick={onDismiss}>
          Not duplicates
        </Button>
        <Button size="sm" variant="primary" icon={<GitMerge className="size-4" />} loading={busy} onClick={() => void merge()}>
          Merge into selected
        </Button>
      </div>
    </li>
  );
}
