import { useEffect, useState } from "react";
import { Link } from "react-router";
import { CloudDownload, HardDrive, RefreshCw, Trash2, X } from "lucide-react";
import type { DevicePin } from "@/api/types";
import { formatBytes, plural } from "@/lib/format";
import { useDownloads } from "@/stores/downloads";
import { useOffline } from "@/stores/net";
import { db } from "@/offline/db";
import { reconcile, refreshPins, removeAllDownloads, storageEstimate, unpin } from "@/offline/downloads";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/Dialog";
import { Cover, Empty, PageHeader, ProgressBar, Section } from "@/components/ui/Misc";

async function pinLabel(p: DevicePin): Promise<{ label: string; sub: string; cover: string | null; to: string }> {
  switch (p.entity_type) {
    case "album": {
      const a = (await db.albums.get(p.entity_id))?.data.album;
      return { label: a?.title ?? "Album", sub: a?.artist_credit ?? "", cover: a?.cover ?? null, to: `/albums/${p.entity_id}` };
    }
    case "artist": {
      const a = (await db.artists.get(p.entity_id))?.data.artist;
      return { label: a?.name ?? "Artist", sub: "Artist", cover: a?.image ?? null, to: `/artists/${p.entity_id}` };
    }
    case "playlist": {
      const pl = (await db.playlists.get(p.entity_id))?.data.playlist;
      return { label: pl?.name ?? "Playlist", sub: "Playlist", cover: pl?.cover ?? pl?.covers[0] ?? null, to: `/playlists/${p.entity_id}` };
    }
    case "track": {
      const t = (await db.tracks.get(p.entity_id))?.data.track;
      return { label: t?.title ?? "Track", sub: t?.artist_credit ?? "", cover: t?.cover ?? null, to: `/tracks/${p.entity_id}` };
    }
    default:
      return { label: p.entity_id, sub: p.entity_type, cover: null, to: "/" };
  }
}

export function DownloadsPage() {
  const offline = useOffline();
  const pins = useDownloads((s) => s.pins);
  const downloaded = useDownloads((s) => s.downloaded);
  const active = useDownloads((s) => s.active);
  const pending = useDownloads((s) => s.pending);
  const failed = useDownloads((s) => s.failed);
  const bytes = useDownloads((s) => s.bytes);
  const [estimate, setEstimate] = useState<{ usage: number; quota: number } | null>(null);
  const [confirm, setConfirm] = useState(false);
  const labels = useLiveQuery(() => Promise.all(pins.map(async (p) => ({ p, ...(await pinLabel(p)) }))), [pins]);
  useEffect(() => {
    void storageEstimate().then(setEstimate);
  }, [bytes]);
  const activeList = Object.entries(active);

  return (
    <div>
      <PageHeader
        title="Downloads"
        subtitle="Music pinned for offline listening on this device. Pins sync with the server, so downloads resume anywhere you sign in with this device."
        actions={
          <>
            <Button icon={<RefreshCw className="size-4" />} disabled={offline} onClick={() => void refreshPins().then(() => reconcile())}>
              Sync now
            </Button>
            <Button variant="ghost" icon={<Trash2 className="size-4" />} onClick={() => setConfirm(true)} disabled={!downloaded.size}>
              Remove all
            </Button>
          </>
        }
      />
      <div className="mb-8 grid gap-3 sm:grid-cols-3">
        <div className="rounded-2xl border border-line bg-surface p-4">
          <div className="text-xs text-muted">Tracks on this device</div>
          <div className="mt-1 text-2xl font-semibold">{downloaded.size.toLocaleString()}</div>
        </div>
        <div className="rounded-2xl border border-line bg-surface p-4">
          <div className="text-xs text-muted">Space used</div>
          <div className="mt-1 text-2xl font-semibold">{formatBytes(bytes)}</div>
        </div>
        <div className="rounded-2xl border border-line bg-surface p-4">
          <div className="text-xs text-muted">Browser storage</div>
          <div className="mt-1 text-2xl font-semibold">{estimate ? `${formatBytes(estimate.usage)} / ${formatBytes(estimate.quota)}` : "—"}</div>
          {estimate && estimate.quota > 0 && <ProgressBar value={estimate.usage / estimate.quota} className="mt-2" />}
        </div>
      </div>

      {(activeList.length > 0 || pending > 0) && (
        <Section title="In progress" subtitle={pending ? `${plural(pending, "track")} waiting` : undefined}>
          <ul className="space-y-2">
            {activeList.map(([id, p]) => (
              <li key={id} className="flex items-center gap-3 text-sm">
                <CloudDownload className="size-4 animate-pulse text-accent" />
                <ActiveTitle id={id} />
                <ProgressBar value={p.total ? p.loaded / p.total : 0} className="max-w-xs" />
                <span className="w-28 text-right text-xs text-muted tabular-nums">
                  {formatBytes(p.loaded)}
                  {p.total ? ` / ${formatBytes(p.total)}` : ""}
                </span>
              </li>
            ))}
          </ul>
        </Section>
      )}

      {Object.keys(failed).length > 0 && (
        <Section title="Failed">
          <ul className="space-y-1 text-sm">
            {Object.entries(failed).map(([id, err]) => (
              <li key={id} className="flex items-center gap-3">
                <ActiveTitle id={id} />
                <span className="text-xs text-red-300">{err}</span>
              </li>
            ))}
          </ul>
        </Section>
      )}

      <Section title="Pinned">
        {pins.length === 0 ? (
          <Empty icon={<HardDrive className="size-10" />} title="Nothing pinned">
            Use “Download for offline” on an album, artist, playlist or track.
          </Empty>
        ) : (
          <ul className="space-y-1">
            {(labels ?? []).map(({ p, label, sub, cover, to }) => (
              <li key={`${p.entity_type}:${p.entity_id}`} className="flex items-center gap-3 rounded-lg px-2 py-1.5 hover:bg-white/5">
                <Cover hash={cover} alt="" seed={p.entity_id} size={64} className="size-10" rounded={p.entity_type === "artist" ? "rounded-full" : "rounded"} />
                <div className="min-w-0 flex-1">
                  <Link to={to} dir="auto" className="block truncate text-sm hover:underline">
                    {label}
                  </Link>
                  <div dir="auto" className="truncate text-xs text-muted">
                    {sub}
                  </div>
                </div>
                <span className="text-xs text-muted">{p.quality}</span>
                <IconButton size="sm" label="Remove download" onClick={() => void unpin(p.entity_type, p.entity_id)}>
                  <X className="size-4" />
                </IconButton>
              </li>
            ))}
          </ul>
        )}
      </Section>
      <ConfirmDialog
        open={confirm}
        onClose={() => setConfirm(false)}
        title="Remove all downloads?"
        message="Downloaded files are deleted from this device. Pins stay, so they download again on the next sync unless you unpin them."
        confirmLabel="Remove"
        danger
        onConfirm={() => void removeAllDownloads()}
      />
    </div>
  );
}

function ActiveTitle({ id }: { id: string }) {
  const t = useLiveQuery(() => db.tracks.get(id), [id]);
  return (
    <span dir="auto" className="min-w-0 flex-1 truncate">
      {t?.data.track.title ?? id}
      {t ? <span className="text-muted"> · {t.data.track.artist_credit}</span> : null}
    </span>
  );
}
