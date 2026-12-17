import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link2, Upload } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { invalidateEntities, qk } from "@/api/queryClient";
import { remoteArtUrl } from "@/api/urls";
import type { AlbumDetail } from "@/api/types";
import { Dialog } from "@/components/ui/Dialog";
import { Button, Spinner } from "@/components/ui/Button";
import { TextInput } from "@/components/ui/Inputs";
import { Empty, ErrorState, Loading } from "@/components/ui/Misc";
const toast = toastFor("library");

export function CoverPicker({ albumId, open, onClose }: { albumId: string; open: boolean; onClose: () => void }) {
  const qc = useQueryClient();
  const file = useRef<HTMLInputElement>(null);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const q = useQuery({ queryKey: qk.albumCovers(albumId), queryFn: () => api.albums.covers(albumId), enabled: open });

  const done = (d: AlbumDetail) => {
    qc.setQueryData(qk.album(albumId), d);
    invalidateEntities(["album"]);
    toast.success("Cover updated");
    onClose();
  };
  const fromUrl = async (u: string) => {
    setBusy(u);
    try {
      done(await api.albums.coverFromUrl(albumId, { url: u }));
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };
  const upload = async (f: File) => {
    setBusy("upload");
    try {
      done(await api.albums.uploadCover(albumId, f));
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Dialog open={open} onClose={onClose} size="xl" title="Change cover">
      <div className="mb-4 flex flex-wrap gap-2">
        <form
          className="flex min-w-64 flex-1 gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (url.trim()) void fromUrl(url.trim());
          }}
        >
          <TextInput icon={<Link2 className="size-4" />} placeholder="Image URL" value={url} onChange={(e) => setUrl(e.target.value)} aria-label="Image URL" />
          <Button type="submit" disabled={!url.trim()} loading={busy === url.trim() && !!url}>
            Use URL
          </Button>
        </form>
        <input
          ref={file}
          type="file"
          accept="image/*"
          hidden
          onChange={(e) => {
            const f = e.target.files?.[0];
            if (f) void upload(f);
            e.target.value = "";
          }}
        />
        <Button icon={<Upload className="size-4" />} loading={busy === "upload"} onClick={() => file.current?.click()}>
          Upload image
        </Button>
      </div>
      {q.isPending && <Loading label="Looking for covers…" />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data?.length === 0 && <Empty title="No candidates found" />}
      <div className="grid max-h-[60vh] grid-cols-2 gap-3 overflow-y-auto sm:grid-cols-3 md:grid-cols-4">
        {q.data?.map((c) => (
          <button
            key={c.url}
            type="button"
            onClick={() => void fromUrl(c.url)}
            disabled={!!busy}
            className="group relative overflow-hidden rounded-lg border border-line text-left hover:border-accent"
          >
            <img src={remoteArtUrl(c.thumbnail_url ?? c.url) ?? undefined} alt="" loading="lazy" className="aspect-square w-full bg-surface-3 object-cover" />
            <div className="flex items-center justify-between px-2 py-1 text-[11px] text-muted">
              <span>{c.source}</span>
              {c.width && c.height && (
                <span className={c.width < 500 ? "text-amber-300" : ""}>
                  {c.width}×{c.height}
                </span>
              )}
            </div>
            {busy === c.url && (
              <div className="absolute inset-0 flex items-center justify-center bg-black/60">
                <Spinner />
              </div>
            )}
          </button>
        ))}
      </div>
    </Dialog>
  );
}
