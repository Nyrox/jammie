import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Import, ListMusic, MoreHorizontal, Pin, Plus, Radio, Sparkles } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { PlaylistKind, PlaylistSummary } from "@/api/types";
import { formatLongDuration, plural } from "@/lib/format";
import { playPlaylist } from "@/lib/playback";
import { useOffline } from "@/stores/net";
import { createPlaylist } from "@/offline/actions";
import { offlinePlaylists } from "@/offline/library";
import { useLiveQuery } from "@/components/layout/useLiveQuery";
import { Mosaic } from "@/components/library/Mixes";
import { CardPlayButton } from "@/components/library/CardPlayButton";
import { useMenus } from "@/components/menus/menus";
import { FilterBox, ListToolbar } from "@/components/library/ListControls";
import { Button, IconButton } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Field, Switch, TextArea, TextInput } from "@/components/ui/Inputs";
import { Empty, ErrorState, Loading, PageHeader, Tabs } from "@/components/ui/Misc";
const toast = toastFor("library");

const KIND_LABEL: Record<PlaylistKind, string> = { manual: "playlists", smart: "smart playlists", radio: "radio playlists" };

export function PlaylistsPage() {
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.playlists, queryFn: api.playlists.list, enabled: !offline });
  const off = useLiveQuery(offlinePlaylists, [], offline);
  const [dialog, setDialog] = useState<null | "new" | "import">(null);
  const [kind, setKind] = useState<"all" | PlaylistKind>("all");
  const list = (offline ? off : q.data) ?? [];
  const [name, setName] = useState("");
  const needle = name.trim().toLocaleLowerCase();
  const shown = list.filter((p) => (kind === "all" || p.kind === kind) && (!needle || p.name.toLocaleLowerCase().includes(needle)));
  const loading = offline ? off === undefined : q.isPending;

  return (
    <div>
      <PageHeader
        title="Playlists"
        subtitle={plural(list.length, "playlist")}
      >
        <ListToolbar
          tools={
            <>
              <FilterBox collapsible syntax={false} value={name} onChange={setName} placeholder="Filter playlists…" />
              <IconButton label="Import from URL…" disabled={offline} onClick={() => setDialog("import")}>
                <Import className="size-[18px]" />
              </IconButton>
              <IconButton label="New playlist…" onClick={() => setDialog("new")}>
                <Plus className="size-5" />
              </IconButton>
            </>
          }
        >
          <Tabs
            value={kind}
            onChange={setKind}
            tabs={[
              { value: "all", label: "All" },
              { value: "manual", label: "Playlists" },
              { value: "smart", label: "Smart" },
              { value: "radio", label: "Radio" },
            ]}
          />
        </ListToolbar>
      </PageHeader>
      {loading && <Loading />}
      {!offline && q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {!loading && !(!offline && q.isError) && shown.length === 0 && (
        <Empty icon={<ListMusic className="size-10" />} title={kind === "all" ? "No playlists yet" : `No ${KIND_LABEL[kind]}`} />
      )}
      <div className="grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-x-4 gap-y-6">
        {shown.map((p) => (
          <PlaylistCard key={p.id} p={p} />
        ))}
      </div>
      {dialog === "new" && <NewPlaylistDialog onClose={() => setDialog(null)} />}
      {dialog === "import" && <ImportPlaylistDialog onClose={() => setDialog(null)} />}
    </div>
  );
}

export function PlaylistCard({ p }: { p: PlaylistSummary }) {
  const menus = useMenus();
  return (
    <div className="group relative min-w-0" onContextMenu={(e) => menus.playlist(e, p)}>
      <div className="relative">
        <Link to={`/playlists/${p.id}`} className="block">
          <div className="relative shadow-lg shadow-black/30">
            <Mosaic covers={p.cover ? [p.cover] : p.covers} alt={p.name} seed={p.id} className="w-full transition group-hover:brightness-75" />
            <span className="absolute top-1.5 left-1.5 flex gap-1">
              {p.kind === "smart" && (
                <span className="rounded-full bg-black/60 p-1" title="Smart playlist">
                  <Sparkles className="size-3.5" />
                </span>
              )}
              {p.kind === "radio" && (
                <span className="rounded-full bg-black/60 p-1" title="Radio playlist">
                  <Radio className="size-3.5" />
                </span>
              )}
              {p.pinned && (
                <span className="rounded-full bg-black/60 p-1" title="Pinned to sidebar">
                  <Pin className="size-3.5" />
                </span>
              )}
            </span>
          </div>
        </Link>
        <CardPlayButton label={`Play ${p.name}`} onPlay={() => playPlaylist(p.id)} />
      </div>
      <div className="mt-2 flex items-start gap-1">
        <div className="min-w-0 flex-1">
          <Link to={`/playlists/${p.id}`} dir="auto" className="block truncate text-sm font-semibold hover:underline">
            {p.name}
          </Link>
          <div className="truncate text-xs text-muted">
            {plural(p.track_count, "song")} · {formatLongDuration(p.duration_ms)}
          </div>
        </div>
        <button
          type="button"
          aria-label={`More actions for ${p.name}`}
          title="More actions"
          onClick={(e) => menus.playlist(e, p)}
          className="mt-0.5 rounded p-0.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-white/10 hover:text-white focus-visible:opacity-100 [@media(pointer:coarse)]:opacity-100"
        >
          <MoreHorizontal className="size-4" />
        </button>
      </div>
    </div>
  );
}

function NewPlaylistDialog({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate();
  const offline = useOffline();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [smart, setSmart] = useState(false);
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState("100");
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title="New playlist"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!name.trim() || (smart && !query.trim())}
            onClick={async () => {
              setBusy(true);
              try {
                const id = await createPlaylist({
                  name: name.trim(),
                  ...(description.trim() ? { description: description.trim() } : {}),
                  kind: smart ? "smart" : "manual",
                  ...(smart ? { smart_query: query.trim(), smart_limit: Number(limit) || 100 } : {}),
                  track_ids: [],
                });
                onClose();
                navigate(`/playlists/${id}`);
              } catch (e) {
                toast.error(errorMessage(e));
              } finally {
                setBusy(false);
              }
            }}
          >
            Create
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="Name">
          <TextInput value={name} onChange={(e) => setName(e.target.value)} autoFocus />
        </Field>
        <Field label="Description">
          <TextArea rows={2} value={description} onChange={(e) => setDescription(e.target.value)} />
        </Field>
        <Switch
          checked={smart}
          onChange={setSmart}
          disabled={offline}
          label="Smart playlist"
          description="Songs are picked by a filter and update automatically as your library changes."
        />
        {smart && (
          <>
            <Field label="Filter">
              <FilterBox value={query} onChange={setQuery} placeholder="e.g. genre:shoegaze rating:>=7 added:<90d" />
            </Field>
            <Field label="Limit">
              <TextInput inputMode="numeric" value={limit} onChange={(e) => setLimit(e.target.value)} className="w-32" />
            </Field>
          </>
        )}
      </div>
    </Dialog>
  );
}

function ImportPlaylistDialog({ onClose }: { onClose: () => void }) {
  const [url, setUrl] = useState("");
  const [name, setName] = useState("");
  const [download, setDownload] = useState(false);
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title="Import playlist"
      description="Paste a Spotify, YouTube, SoundCloud or Bandcamp playlist URL. Songs are matched to your library; the rest stay playable as streams."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!url.trim()}
            onClick={async () => {
              setBusy(true);
              try {
                await api.playlists.import({ url: url.trim(), ...(name.trim() ? { name: name.trim() } : {}), download_missing: download });
                toast.success("Importing playlist", { description: "It appears when matching finishes — see Activity." });
                onClose();
              } catch (e) {
                toast.error(errorMessage(e));
              } finally {
                setBusy(false);
              }
            }}
          >
            Import
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <Field label="Playlist URL">
          <TextInput value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://open.spotify.com/playlist/…" autoFocus />
        </Field>
        <Field label="Name (optional)">
          <TextInput value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Switch checked={download} onChange={setDownload} label="Download missing songs" description="Queue downloads for songs not in your library." />
      </div>
    </Dialog>
  );
}
