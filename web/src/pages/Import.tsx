import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { ArrowUp, CheckCircle2, File, Folder, FolderUp, HardDrive, Import as ImportIcon, Music, Server, Upload, X } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api, uploadFiles } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { JellyfinConnect, JellyfinServerInfo } from "@/api/types";
import { formatBytes, plural } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useAuth } from "@/stores/auth";
import { useOffline } from "@/stores/net";
import { Button, LinkButton, Spinner } from "@/components/ui/Button";
import { pollQuickConnect } from "@/components/settings/oauth";
import { Checkbox, Field, Select, Switch, TextInput } from "@/components/ui/Inputs";
import { InfoTip } from "@/components/ui/InfoTip";
import { Empty, ErrorState, Loading, PageHeader, ProgressBar, Tabs } from "@/components/ui/Misc";
const toast = toastFor("downloads");

type Tab = "upload" | "folder" | "jellyfin" | "lastfm" | "bandcamp" | "export";

export function ImportPage() {
  const offline = useOffline();
  const features = useAuth((s) => s.server?.features);
  const [tab, setTab] = useState<Tab>("upload");
  if (offline) return <Empty icon={<ImportIcon className="size-10" />} title="Importing needs a connection" />;
  return (
    <div>
      <PageHeader title="Import" tip="Duplicates are detected by fingerprint and merged into one song with several sources.">
        <Tabs<Tab>
          value={tab}
          onChange={setTab}
          tabs={[
            { value: "upload", label: "Upload" },
            { value: "folder", label: "Server folder" },
            { value: "jellyfin", label: "Jellyfin" },
            { value: "lastfm", label: "Last.fm" },
            { value: "bandcamp", label: "Bandcamp purchases" },
            { value: "export", label: "Export" },
          ]}
        />
      </PageHeader>
      {tab === "upload" && <UploadPanel />}
      {tab === "folder" && (features?.folder_import === false ? <Empty title="Folder import is disabled">Set JAMMIE_IMPORT_ROOTS on the server to enable it.</Empty> : <FolderPanel />)}
      {tab === "jellyfin" && <JellyfinWizard />}
      {tab === "lastfm" && <LastfmPanel />}
      {tab === "bandcamp" && <BandcampPanel />}
      {tab === "export" && <ExportPanel />}
    </div>
  );
}

const AUDIO_EXT = /\.(flac|mp3|m4a|mp4|aac|alac|ogg|oga|opus|wav|wave|aif|aiff|ape|wv|wma|dsf|dff|mka|webm)$/i;
const SIDE_EXT = /\.(jpe?g|png|webp|cue|lrc|log)$/i;

interface Picked {
  file: File;
  path: string;
}

async function readEntry(entry: FileSystemEntry, prefix = ""): Promise<Picked[]> {
  if (entry.isFile) {
    const file = await new Promise<File>((res, rej) => (entry as FileSystemFileEntry).file(res, rej));
    return [{ file, path: prefix + file.name }];
  }
  if (entry.isDirectory) {
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    const all: FileSystemEntry[] = [];
    // readEntries returns batches until empty.
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((res, rej) => reader.readEntries(res, rej));
      if (!batch.length) break;
      all.push(...batch);
    }
    const nested = await Promise.all(all.map((e) => readEntry(e, `${prefix}${entry.name}/`)));
    return nested.flat();
  }
  return [];
}

function UploadPanel() {
  const [files, setFiles] = useState<Picked[]>([]);
  const [progress, setProgress] = useState<{ loaded: number; total: number } | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [drag, setDrag] = useState(false);
  const abort = useRef<AbortController | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const dirInput = useRef<HTMLInputElement>(null);

  const add = (list: Picked[]) => {
    const keep = list.filter((f) => AUDIO_EXT.test(f.path) || SIDE_EXT.test(f.path));
    setFiles((cur) => {
      const seen = new Set(cur.map((f) => f.path));
      return [...cur, ...keep.filter((f) => !seen.has(f.path))];
    });
    setDone(null);
  };
  const audio = files.filter((f) => AUDIO_EXT.test(f.path));
  const total = files.reduce((s, f) => s + f.file.size, 0);

  const start = async () => {
    abort.current = new AbortController();
    setProgress({ loaded: 0, total });
    try {
      const r = await uploadFiles(files, (loaded, t) => setProgress({ loaded, total: t }), abort.current.signal);
      setDone(r.job_id);
      setFiles([]);
      toast.success(`Uploaded ${plural(r.files, "file")}`, { description: "Importing — follow it in Activity." });
    } catch (e) {
      if (!(e instanceof DOMException && e.name === "AbortError")) toast.error(errorMessage(e));
    } finally {
      setProgress(null);
      abort.current = null;
    }
  };

  return (
    <div className="max-w-3xl">
      <div
        onDragOver={(e) => {
          e.preventDefault();
          setDrag(true);
        }}
        onDragLeave={() => setDrag(false)}
        onDrop={async (e) => {
          e.preventDefault();
          setDrag(false);
          const items = [...e.dataTransfer.items].map((i) => i.webkitGetAsEntry()).filter((x): x is FileSystemEntry => !!x);
          if (items.length) add((await Promise.all(items.map((i) => readEntry(i)))).flat());
          else add([...e.dataTransfer.files].map((f) => ({ file: f, path: f.name })));
        }}
        className={cn(
          "flex flex-col items-center justify-center gap-3 rounded-2xl border-2 border-dashed p-10 text-center transition",
          drag ? "border-accent bg-accent-soft" : "border-line",
        )}
      >
        <Upload className="size-10 text-white/40" />
        <div className="flex items-center gap-2 text-lg font-semibold">
          Drop music files or folders here
          <InfoTip text="FLAC, MP3, AAC/ALAC, Opus, Vorbis, WAV, AIFF… Cover images and .cue/.lrc files next to them are used too." />
        </div>
        <div className="flex gap-2">
          <Button icon={<File className="size-4" />} onClick={() => fileInput.current?.click()}>
            Choose files
          </Button>
          <Button icon={<FolderUp className="size-4" />} onClick={() => dirInput.current?.click()}>
            Choose folder
          </Button>
        </div>
        <input ref={fileInput} type="file" multiple hidden accept="audio/*,.flac,.opus,.ape,.wv,.cue,.lrc,image/*" onChange={(e) => {
          add([...(e.target.files ?? [])].map((f) => ({ file: f, path: f.name })));
          e.target.value = "";
        }} />
        <input
          ref={dirInput}
          type="file"
          hidden
          multiple
          {...({ webkitdirectory: "" } as Record<string, string>)}
          onChange={(e) => {
            add([...(e.target.files ?? [])].map((f) => ({ file: f, path: f.webkitRelativePath || f.name })));
            e.target.value = "";
          }}
        />
      </div>

      {files.length > 0 && (
        <div className="mt-4 rounded-xl border border-line bg-surface p-4">
          <div className="mb-3 flex items-center gap-3">
            <Music className="size-4 text-muted" />
            <span className="flex-1 text-sm">
              {plural(audio.length, "audio file")}
              {files.length > audio.length ? ` + ${files.length - audio.length} extras` : ""} · {formatBytes(total)}
            </span>
            {!progress && (
              <Button variant="ghost" size="sm" onClick={() => setFiles([])}>
                Clear
              </Button>
            )}
            {progress ? (
              <Button size="sm" icon={<X className="size-4" />} onClick={() => abort.current?.abort()}>
                Cancel
              </Button>
            ) : (
              <Button variant="primary" size="sm" icon={<Upload className="size-4" />} onClick={() => void start()} disabled={!audio.length}>
                Upload
              </Button>
            )}
          </div>
          {progress && (
            <div className="mb-3 flex items-center gap-3">
              <ProgressBar value={progress.total ? progress.loaded / progress.total : 0} className="flex-1" />
              <span className="text-xs text-muted tabular-nums">
                {formatBytes(progress.loaded)} / {formatBytes(progress.total)}
              </span>
            </div>
          )}
          <ul className="max-h-64 overflow-y-auto text-xs text-muted">
            {files.slice(0, 500).map((f) => (
              <li key={f.path} dir="auto" className="truncate py-0.5">
                {f.path}
              </li>
            ))}
            {files.length > 500 && <li>…and {files.length - 500} more</li>}
          </ul>
        </div>
      )}
      {done && (
        <p className="mt-4 flex items-center gap-2 text-sm text-emerald-300">
          <CheckCircle2 className="size-4" /> Upload complete — the import is running.{" "}
          <Link to="/activity" className="underline">
            View progress
          </Link>
        </p>
      )}
    </div>
  );
}

function FolderPanel() {
  const [path, setPath] = useState<string | undefined>(undefined);
  const [deleteAfter, setDeleteAfter] = useState(false);
  const q = useQuery({ queryKey: qk.folders(path ?? ""), queryFn: () => api.imports.folders(path) });
  // With a single import root there's nothing to choose at the top level: open it directly.
  const onlyRoot = q.data && q.data.path === "" && q.data.roots.length === 1 ? q.data.roots[0] : undefined;
  useEffect(() => {
    if (onlyRoot) setPath(onlyRoot);
  }, [onlyRoot]);
  const atTop = !q.data || q.data.path === "";
  const importNow = async (p: string) => {
    try {
      await api.imports.folder({ path: p, delete_after_import: deleteAfter });
      toast.success("Folder import started", { description: p });
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  return (
    <div className="max-w-3xl">
      {q.isPending && <Loading />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      {q.data && (
        <div className="rounded-xl border border-line bg-surface">
          <div className="flex flex-wrap items-center gap-2 border-b border-line p-3">
            <Server className="size-4 text-muted" />
            <Select
              className="w-auto"
              value={q.data.roots.find((r) => q.data.path !== "" && q.data.path.startsWith(r)) ?? ""}
              onChange={(e) => setPath(e.target.value || undefined)}
              aria-label="Import root"
            >
              {atTop && <option value="">Choose a folder…</option>}
              {q.data.roots.map((r) => (
                <option key={r} value={r}>
                  {r}
                </option>
              ))}
            </Select>
            <span dir="auto" className="min-w-0 flex-1 truncate font-mono text-xs text-muted">
              {q.data.path}
            </span>
            {q.data.parent && (
              <Button size="sm" variant="ghost" icon={<ArrowUp className="size-4" />} onClick={() => setPath(q.data.parent!)}>
                Up
              </Button>
            )}
          </div>
          <ul className="max-h-[50vh] overflow-y-auto p-1">
            {q.data.entries.length === 0 && <li className="p-4 text-center text-sm text-muted">Empty folder</li>}
            {q.data.entries.map((e) => (
              <li key={e.path}>
                {e.is_dir ? (
                  <div className="group flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-white/5">
                    <Folder className="size-4 text-amber-300/80" />
                    <button type="button" dir="auto" className="min-w-0 flex-1 truncate text-left text-sm hover:underline" title="Open folder" onClick={() => setPath(e.path)}>
                      {e.name}
                    </button>
                    <Button size="sm" variant="ghost" className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100" onClick={() => void importNow(e.path)}>
                      Import
                    </Button>
                  </div>
                ) : (
                  <div className="flex items-center gap-2 px-2 py-1 text-sm text-muted">
                    <File className="size-4" />
                    <span dir="auto" className="min-w-0 flex-1 truncate">
                      {e.name}
                    </span>
                    <span className="text-xs">{formatBytes(e.size_bytes)}</span>
                  </div>
                )}
              </li>
            ))}
          </ul>
          <div className="flex flex-wrap items-center gap-4 border-t border-line p-3">
            <Switch checked={deleteAfter} onChange={setDeleteAfter} label="Delete source files after import" description="Files are copied into storage first." />
            <Button
              variant="primary"
              className="ml-auto"
              icon={<HardDrive className="size-4" />}
              disabled={atTop}
              title={atTop ? "Open a folder first" : undefined}
              onClick={() => void importNow(q.data.path)}
            >
              Import this folder
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

function JellyfinWizard() {
  const [conn, setConn] = useState<JellyfinConnect>({ url: "" });
  const [mode, setMode] = useState<"quick" | "password">("quick");
  const [info, setInfo] = useState<JellyfinServerInfo | null>(null);
  const [user, setUser] = useState("");
  const [libs, setLibs] = useState<Set<string>>(new Set());
  const [opts, setOpts] = useState({ plays: true, favs: true, playlists: true });
  const [busy, setBusy] = useState(false);
  const [started, setStarted] = useState(false);
  // Quick Connect: the code to approve in Jellyfin while we poll.
  const [qc, setQc] = useState<{ code: string; expiresAt: number } | null>(null);
  const qcAbort = useRef<AbortController | null>(null);
  useEffect(() => () => qcAbort.current?.abort(), []);

  const applyConnection = async (body: JellyfinConnect) => {
    const r = await api.imports.jellyfinConnect(body);
    setConn(body);
    setInfo(r);
    setUser(r.user_id ?? r.users[0]?.id ?? "");
    setLibs(new Set(r.libraries.filter((l) => l.collection_type === "music").map((l) => l.id)));
  };

  const connect = async (kind: "password" | "key") => {
    if (!conn.url.trim()) {
      toast.error("Enter the server URL first");
      return;
    }
    setBusy(true);
    try {
      await applyConnection(
        kind === "key" ? { url: conn.url.trim(), api_key: conn.api_key } : { url: conn.url.trim(), username: conn.username, password: conn.password },
      );
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  /** Quick Connect: get a code, wait until it's approved in Jellyfin, connect with the token. */
  const quickConnect = async () => {
    qcAbort.current?.abort();
    const ctl = new AbortController();
    qcAbort.current = ctl;
    setBusy(true);
    try {
      const sess = await api.integrations.jellyfinQuickConnect({ url: conn.url.trim() });
      setQc({ code: sess.code, expiresAt: sess.expires_at });
      const res = await pollQuickConnect(() => api.integrations.jellyfinQuickConnectStatus(sess.id), { signal: ctl.signal });
      if (res.state === "authorized" && res.access_token) {
        await applyConnection({ url: sess.url, api_key: res.access_token });
        toast.success(res.user_name ? `Signed in to Jellyfin as ${res.user_name}` : "Signed in to Jellyfin");
      } else {
        toast.error("The Quick Connect code expired. Get a new one.");
      }
    } catch (e) {
      if (!(e instanceof DOMException && e.name === "AbortError")) toast.error(errorMessage(e));
    } finally {
      if (qcAbort.current === ctl) {
        qcAbort.current = null;
        setQc(null);
        setBusy(false);
      }
    }
  };
  const cancelQuickConnect = () => {
    qcAbort.current?.abort();
    qcAbort.current = null;
    setQc(null);
    setBusy(false);
  };

  const start = async () => {
    setBusy(true);
    try {
      await api.imports.jellyfin({
        connect: conn,
        user_id: user,
        library_ids: [...libs],
        import_play_counts: opts.plays,
        import_favorites: opts.favs,
        import_playlists: opts.playlists,
      });
      setStarted(true);
      toast.success("Jellyfin import started");
    } catch (e) {
      toast.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (started)
    return (
      <Empty icon={<CheckCircle2 className="size-10 text-emerald-400" />} title="Import running" action={<LinkButton to="/activity">View progress</LinkButton>}>
        Files are copied from Jellyfin, matched against MusicBrainz, and your play counts, favourites and playlists come along.
      </Empty>
    );

  return (
    <div className="max-w-xl">
      <ol className="mb-6 flex items-center gap-2 text-xs text-muted">
        <li className={cn(!info && "font-semibold text-white")}>1. Connect</li>
        <li>→</li>
        <li className={cn(info && "font-semibold text-white")}>2. Choose what to import</li>
      </ol>
      {!info ? (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            if (mode === "quick") void quickConnect();
            else void connect("password");
          }}
        >
          <Field label="Server URL">
            <TextInput
              value={conn.url}
              onChange={(e) => setConn({ ...conn, url: e.target.value })}
              placeholder="http://jellyfin.local:8096"
              required
              disabled={!!qc}
            />
          </Field>
          <Tabs
            value={mode}
            onChange={(m) => {
              cancelQuickConnect();
              setMode(m);
            }}
            tabs={[
              { value: "quick", label: "Quick Connect" },
              { value: "password", label: "Username & password" },
            ]}
          />
          {mode === "quick" ? (
            qc ? (
              <div className="rounded-xl border border-line bg-surface p-4 text-center" aria-live="polite">
                <div className="text-xs font-medium tracking-wide text-muted uppercase">Your code</div>
                <div className="my-2 font-mono text-4xl font-bold tracking-[0.3em] select-all">{qc.code}</div>
                <p className="text-sm text-muted">
                  In Jellyfin, open your profile → Quick Connect and enter this code. It's valid until{" "}
                  {new Date(qc.expiresAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}.
                </p>
                <div className="mt-3 flex items-center justify-center gap-3 text-sm text-muted">
                  <Spinner className="size-4" /> Waiting for approval…
                  <Button size="sm" variant="ghost" onClick={cancelQuickConnect}>
                    Cancel
                  </Button>
                </div>
              </div>
            ) : (
              <>
                <Button
                  type="submit"
                  variant="primary"
                  loading={busy}
                  title="You approve a code in Jellyfin, so your password never passes through Jammie. Quick Connect has to be enabled on the server (Dashboard → General → Quick Connect)."
                >
                  Get code
                </Button>
              </>
            )
          ) : (
            <>
              <Field label="Username">
                <TextInput value={conn.username ?? ""} onChange={(e) => setConn({ ...conn, username: e.target.value })} required autoComplete="off" />
              </Field>
              <Field label="Password">
                <TextInput type="password" value={conn.password ?? ""} onChange={(e) => setConn({ ...conn, password: e.target.value })} autoComplete="off" />
              </Field>
              <Button type="submit" variant="primary" loading={busy}>
                Connect
              </Button>
            </>
          )}
          {!qc && (
            <details className="pt-2 text-sm">
              <summary className="cursor-pointer text-muted select-none">Advanced: connect with an API key</summary>
              <div className="mt-3 flex items-end gap-2">
                <Field label="API key" className="flex-1" hint="Dashboard → API Keys. A server API key sees every user's history.">
                  <TextInput value={conn.api_key ?? ""} onChange={(e) => setConn({ ...conn, api_key: e.target.value })} autoComplete="off" />
                </Field>
                <Button disabled={!conn.api_key?.trim()} loading={busy} onClick={() => void connect("key")}>
                  Connect
                </Button>
              </div>
            </details>
          )}
        </form>
      ) : (
        <div className="space-y-5">
          <div className="rounded-xl border border-line bg-surface p-3 text-sm">
            <div className="font-semibold">{info.server_name}</div>
            <div className="text-xs text-muted">
              Jellyfin {info.version}
              {info.track_count != null ? ` · ${plural(info.track_count, "song")}` : ""}
            </div>
          </div>
          <Field label="Import history and favourites of">
            <Select value={user} onChange={(e) => setUser(e.target.value)}>
              {info.users.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.name}
                </option>
              ))}
            </Select>
          </Field>
          <div>
            <div className="mb-1 text-xs font-medium tracking-wide text-muted uppercase">Libraries</div>
            {info.libraries.map((l) => (
              <Checkbox
                key={l.id}
                checked={libs.has(l.id)}
                onChange={(v) => {
                  const n = new Set(libs);
                  if (v) n.add(l.id);
                  else n.delete(l.id);
                  setLibs(n);
                }}
                label={`${l.name}${l.collection_type ? ` (${l.collection_type})` : ""}`}
              />
            ))}
          </div>
          <div>
            <Switch checked={opts.plays} onChange={(v) => setOpts({ ...opts, plays: v })} label="Play counts & last played" />
            <Switch checked={opts.favs} onChange={(v) => setOpts({ ...opts, favs: v })} label="Favourites → loved" />
            <Switch checked={opts.playlists} onChange={(v) => setOpts({ ...opts, playlists: v })} label="Playlists" />
          </div>
          <div className="flex gap-2">
            <Button variant="ghost" onClick={() => setInfo(null)}>
              Back
            </Button>
            <Button variant="primary" loading={busy} disabled={!libs.size || !user} onClick={() => void start()}>
              Start import
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

const LASTFM_MIN_PLAYS = "jammie-lastfm-import-min-plays";

/** Import the most played Last.fm tracks: preview the counts, then find and download what's missing. */
function LastfmPanel() {
  const features = useAuth((s) => s.server?.features);
  const [input, setInput] = useState(() => localStorage.getItem(LASTFM_MIN_PLAYS) ?? "10");
  const [minPlays, setMinPlays] = useState(() => Math.max(1, Number(localStorage.getItem(LASTFM_MIN_PLAYS)) || 10));
  const [busy, setBusy] = useState(false);
  // Apply the threshold once typing pauses (each preview pages through Last.fm).
  useEffect(() => {
    const n = Math.floor(Number(input));
    if (!Number.isFinite(n) || n < 1) return;
    const t = setTimeout(() => {
      setMinPlays(n);
      localStorage.setItem(LASTFM_MIN_PLAYS, String(n));
    }, 500);
    return () => clearTimeout(t);
  }, [input]);
  const connected = !!features?.lastfm_connected;
  const preview = useQuery({
    queryKey: ["lastfm-import-preview", minPlays],
    queryFn: ({ signal }) => api.imports.lastfmPreview(minPlays, signal),
    enabled: connected,
    staleTime: 5 * 60_000,
  });
  if (!connected)
    return (
      <Empty title="Connect your Last.fm account first" action={<LinkButton to="/settings/integrations">Open settings</LinkButton>}>
        Connect Last.fm under Settings → Integrations to import the songs you listen to most.
      </Empty>
    );
  const p = preview.data;
  const invalid = !(Number(input) >= 1);
  return (
    <div className="max-w-2xl space-y-4">
      <Field
        label={
          <>
            Minimum plays
            <InfoTip text="Adds every song you've played at least this many times on Last.fm (all time). Songs already in your library are skipped; the rest are looked up on YouTube, SoundCloud and Bandcamp in your source priority order, and confident matches are downloaded. Run it again later to pick up new favourites." />
          </>
        }
        hint={invalid ? <>Enter a number of 1 or more.</> : undefined}
      >
        <TextInput inputMode="numeric" value={input} onChange={(e) => setInput(e.target.value.replace(/[^0-9]/g, ""))} className="w-32" aria-label="Minimum plays" />
      </Field>
      {preview.isPending && <Loading label="Reading your Last.fm history…" />}
      {preview.isError && <ErrorState error={preview.error} retry={() => void preview.refetch()} />}
      {p && (
        <div className={cn("space-y-3 rounded-xl border border-line p-4", preview.isFetching && "opacity-70 transition-opacity")}>
          <p className="text-sm">
            <span className="font-semibold">{plural(p.tracks, "song")}</span> played {p.min_plays}+ times by {p.username}:{" "}
            {p.in_library} already in your library, <span className="font-semibold">{p.missing} to find</span>.
          </p>
          {p.truncated && <p className="text-xs text-amber-300">Only your 10,000 most played songs are considered. Raise the minimum to narrow it down.</p>}
          {p.sample.length > 0 && (
            <ul className="space-y-1 text-sm">
              {p.sample.map((t) => (
                <li key={`${t.artist}\u0000${t.title}`} className="flex gap-3">
                  <span dir="auto" className="min-w-0 flex-1 truncate">
                    {t.artist} – {t.title}
                  </span>
                  <span className="shrink-0 text-faint tabular-nums">{plural(t.plays, "play")}</span>
                </li>
              ))}
              {p.missing > p.sample.length && <li className="text-faint">…and {p.missing - p.sample.length} more</li>}
            </ul>
          )}
          <Button
            variant="primary"
            loading={busy}
            disabled={p.missing === 0 || invalid}
            onClick={async () => {
              setBusy(true);
              try {
                await api.imports.lastfm({ min_plays: p.min_plays });
                toast.success(`Looking for ${plural(p.missing, "song")}`, { description: "Progress and the songs that couldn't be found are under Activity." });
              } catch (e) {
                toast.error(errorMessage(e));
              } finally {
                setBusy(false);
              }
            }}
          >
            {p.missing === 0 ? "Everything is in your library" : `Find and download ${plural(p.missing, "song")}`}
          </Button>
        </div>
      )}
    </div>
  );
}

function BandcampPanel() {
  const features = useAuth((s) => s.server?.features);
  const [busy, setBusy] = useState(false);
  if (!features?.bandcamp_purchases)
    return (
      <Empty title="Connect your Bandcamp account first" action={<LinkButton to="/settings/integrations">Open settings</LinkButton>}>
        Add your Bandcamp identity cookie under Settings → Integrations to download your purchases in lossless quality.
      </Empty>
    );
  return (
    <div className="max-w-xl space-y-3">
      <Button
        variant="primary"
        loading={busy}
        title="Downloads every release in your Bandcamp collection as FLAC. Items already in your library are skipped or attached as an extra source."
        onClick={async () => {
          setBusy(true);
          try {
            await api.imports.bandcampCollection();
            toast.success("Importing your Bandcamp collection");
          } catch (e) {
            toast.error(errorMessage(e));
          } finally {
            setBusy(false);
          }
        }}
      >
        Import purchases
      </Button>
    </div>
  );
}

function ExportPanel() {
  const [path, setPath] = useState("");
  const [tags, setTags] = useState(true);
  const [busy, setBusy] = useState(false);
  return (
    <div className="max-w-xl space-y-3">
      <Field label="Destination folder (on the server)" hint="Writes the whole library as Artist/Album/NN Title.ext.">
        <TextInput value={path} onChange={(e) => setPath(e.target.value)} placeholder="/exports/music" />
      </Field>
      <Switch checked={tags} onChange={setTags} label="Write tags" description="Embed the corrected metadata and cover art into the exported files." />
      <Button
        variant="primary"
        loading={busy}
        disabled={!path.trim()}
        onClick={async () => {
          setBusy(true);
          try {
            await api.imports.exportFolder({ path: path.trim(), write_tags: tags });
            toast.success("Export started");
          } catch (e) {
            toast.error(errorMessage(e));
          } finally {
            setBusy(false);
          }
        }}
      >
        Export
      </Button>
    </div>
  );
}
