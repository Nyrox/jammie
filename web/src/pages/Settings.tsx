import { useEffect, useState } from "react";
import { NOTIFY_KINDS } from "@/lib/notify";
import { useBackClose } from "@/lib/backStack";
import { isNative, serverOrigin } from "@/lib/native";
import { ServerSetup } from "@/pages/ServerSetup";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useParams } from "react-router";
import { ArrowDown, ArrowUp, LogOut, Monitor, RotateCcw, Smartphone, Trash2, WifiOff } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type {
  Device,
  DeviceSettings,
  LibrarySettings,
  PlaybackSettings,
  RadioWeights,
  RemoteProvider,
  Settings,
  StreamQuality,
} from "@/api/types";
import { formatBytes, formatDateTime, providerLabel, relativeTime } from "@/lib/format";
import { supportedCodecs } from "@/lib/codecs";
import { cn } from "@/lib/utils";
import { useAuth } from "@/stores/auth";
import { useOffline } from "@/stores/net";
import { usePlayer } from "@/stores/player";
import { resetLocalData } from "@/offline/db";
import { FEATURE_LABELS } from "@/components/library/Reasons";
import { Button, IconButton } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/Dialog";
import { Field, Select, Slider, Switch, TextInput } from "@/components/ui/Inputs";
import { canShareConnection } from "@/lib/relay";
import { useExtension } from "@/lib/extension";
import { Badge, Empty, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";
import { InfoTip } from "@/components/ui/InfoTip";
import { IntegrationsSection } from "@/components/settings/Integrations";
import { Card, useSaveSettings } from "@/components/settings/shared";
import { useUi } from "@/stores/ui";
const toast = toastFor("library");

const SECTIONS = [
  ["account", "Account"],
  ["devices", "Devices"],
  ["appearance", "Appearance"],
  ["notifications", "Notifications"],
  ["playback", "Playback"],
  ["library", "Library"],
  ["integrations", "Integrations"],
  ["radio", "Radio"],
  ["offline", "Offline & storage"],
  ["admin", "Maintenance"],
  ["about", "About"],
] as const;

const QUALITIES: { value: StreamQuality; label: string }[] = [
  { value: "original", label: "Original (no transcoding)" },
  { value: "high", label: "High" },
  { value: "medium", label: "Medium" },
  { value: "low", label: "Low (data saver)" },
];

export function SettingsPage() {
  const offline = useOffline();
  const { section } = useParams();
  const q = useQuery({ queryKey: qk.settings, queryFn: api.settings.get, enabled: !offline });
  useEffect(() => {
    // `/settings/integrations` (sign-in callbacks land there) or `/settings#integrations`.
    const target = window.location.hash.slice(1) || section;
    if (target) document.getElementById(target)?.scrollIntoView();
  }, [q.data, section]);
  return (
    <div className="lg:grid lg:grid-cols-[180px_1fr] lg:gap-8">
      <nav aria-label="Settings sections" className="hidden lg:block">
        <ul className="sticky top-20 space-y-0.5 text-sm">
          {SECTIONS.map(([id, label]) => (
            <li key={id}>
              <a href={`#${id}`} className="block rounded-md px-2 py-1 text-muted hover:bg-white/5 hover:text-white">
                {label}
              </a>
            </li>
          ))}
        </ul>
      </nav>
      <div className="max-w-3xl min-w-0">
        <PageHeader title="Settings" />
        {isNative && <ServerSection />}
        <AccountSection />
        {!offline && <DevicesSection />}
        <AppearanceSection />
        <NotificationsSection />
        <PlaybackSection settings={q.data} />
        {offline ? (
          <Empty compact icon={<WifiOff className="size-8" />} title="Server settings need a connection" />
        ) : q.isPending ? (
          <Loading />
        ) : q.isError ? (
          <ErrorState error={q.error} retry={() => void q.refetch()} />
        ) : (
          <>
            <LibrarySection s={q.data} />
            <IntegrationsSection s={q.data} />
            <RadioSection s={q.data} />
          </>
        )}
        <OfflineSection />
        {!offline && <AdminSection />}
        <AboutSection />
      </div>
    </div>
  );
}

function AccountSection() {
  const me = useAuth((s) => s.me);
  const [cur, setCur] = useState("");
  const [next, setNext] = useState("");
  const [busy, setBusy] = useState(false);
  return (
    <Card id="account" title="Account" description={me ? <>Signed in as {me.username} on {me.device.name}.</> : undefined}>
      <form
        className="grid gap-3 sm:grid-cols-[1fr_1fr_auto] sm:items-end"
        onSubmit={async (e) => {
          e.preventDefault();
          setBusy(true);
          try {
            await api.auth.changePassword({ current_password: cur, new_password: next });
            toast.success("Password changed");
            setCur("");
            setNext("");
          } catch (err) {
            toast.error(errorMessage(err));
          } finally {
            setBusy(false);
          }
        }}
      >
        <Field label="Current password">
          <TextInput type="password" autoComplete="current-password" value={cur} onChange={(e) => setCur(e.target.value)} required />
        </Field>
        <Field label="New password">
          <TextInput type="password" autoComplete="new-password" minLength={8} value={next} onChange={(e) => setNext(e.target.value)} required />
        </Field>
        <Button type="submit" loading={busy} disabled={next.length < 8}>
          Change
        </Button>
      </form>
      <div className="mt-4">
        <Button variant="ghost" icon={<LogOut className="size-4" />} onClick={() => void useAuth.getState().logout()}>
          Log out
        </Button>
      </div>
    </Card>
  );
}

function QualitySelect({ value, onChange, label }: { value: StreamQuality; onChange: (q: StreamQuality) => void; label: string }) {
  return (
    <Field label={label}>
      <Select value={value} onChange={(e) => onChange(e.target.value as StreamQuality)}>
        {QUALITIES.map((x) => (
          <option key={x.value} value={x.value}>
            {x.label}
          </option>
        ))}
      </Select>
    </Field>
  );
}

/** Android app: which server it uses. */
function ServerSection() {
  const [changing, setChanging] = useState(false);
  useBackClose(changing, () => setChanging(false));
  if (changing) return <div className="fixed inset-0 z-50 bg-bg"><ServerSetup onCancel={() => setChanging(false)} /></div>;
  return (
    <Card id="server" title="Server">
      <div className="flex flex-wrap items-center gap-3">
        <span className="font-mono text-sm">{serverOrigin().replace(/^https?:\/\//, "")}</span>
        <Button onClick={() => setChanging(true)}>Change…</Button>
      </div>
    </Card>
  );
}

function DevicesSection() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: qk.devices, queryFn: api.devices.list });
  const [revoke, setRevoke] = useState<Device | null>(null);
  const update = async (d: Device, patch: { name?: string; settings?: DeviceSettings }) => {
    try {
      await api.devices.update(d.id, patch);
      void qc.invalidateQueries({ queryKey: qk.devices });
      if (d.current) void useAuth.getState().refreshMe();
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  return (
    <Card id="devices" title="Devices" description="Every signed-in device has its own token, stream quality and offline pins. Revoking signs it out.">
      {q.isPending && <Loading className="py-6" />}
      {q.isError && <ErrorState error={q.error} retry={() => void q.refetch()} />}
      <ul className="space-y-2">
        {q.data?.map((d) => (
          <li key={d.id} className={cn("rounded-xl border p-3", d.current ? "border-accent/50" : "border-line")}>
            <div className="flex items-center gap-3">
              {d.platform === "android" || d.platform === "ios" ? <Smartphone className="size-5 text-muted" /> : <Monitor className="size-5 text-muted" />}
              <div className="min-w-0 flex-1">
                <input
                  defaultValue={d.name}
                  aria-label="Device name"
                  dir="auto"
                  onBlur={(e) => {
                    const v = e.target.value.trim();
                    if (v && v !== d.name) void update(d, { name: v });
                  }}
                  className="w-full truncate bg-transparent text-sm font-medium outline-none focus:underline"
                />
                <div className="text-xs text-muted" title={d.user_agent ?? undefined}>
                  {d.platform} · {d.online ? <span className="text-emerald-300">online</span> : `seen ${relativeTime(d.last_seen_at)}`}
                  {d.last_ip ? ` · ${d.last_ip}` : ""} · added {formatDateTime(d.created_at)}
                  {d.pin_count ? ` · ${d.pin_count} offline pins` : ""}
                </div>
              </div>
              {d.current ? (
                <Badge className="bg-accent text-accent-fg">this device</Badge>
              ) : (
                <IconButton size="sm" label="Revoke" onClick={() => setRevoke(d)}>
                  <Trash2 className="size-4" />
                </IconButton>
              )}
            </div>
            <div className="mt-3 grid gap-3 sm:grid-cols-2">
              <QualitySelect label="Streaming quality" value={d.settings.stream_quality} onChange={(v) => void update(d, { settings: { ...d.settings, stream_quality: v } })} />
              <QualitySelect label="Offline download quality" value={d.settings.offline_quality} onChange={(v) => void update(d, { settings: { ...d.settings, offline_quality: v } })} />
            </div>
          </li>
        ))}
      </ul>
      <ConfirmDialog
        open={!!revoke}
        onClose={() => setRevoke(null)}
        title="Revoke device?"
        message={revoke ? `“${revoke.name}” will be signed out and its offline pins removed.` : ""}
        confirmLabel="Revoke"
        danger
        onConfirm={async () => {
          if (!revoke) return;
          try {
            await api.devices.revoke(revoke.id);
            void qc.invalidateQueries({ queryKey: qk.devices });
          } catch (e) {
            toast.error(errorMessage(e));
          }
        }}
      />
    </Card>
  );
}

function NotificationsSection() {
  const n = useUi((s) => s.notifications);
  const set = useUi.getState().setNotifications;
  return (
    <Card id="notifications" title="Notifications">
      <div className="space-y-3">
        <Switch checked={n.enabled} onChange={(v) => set({ enabled: v })} label="Show notifications" />
        {n.enabled && (
          <div className="space-y-3 border-l border-line pl-4">
            {NOTIFY_KINDS.map(({ kind, label }) => (
              <Switch key={kind} checked={n[kind]} onChange={(v) => set({ [kind]: v })} label={label} />
            ))}
          </div>
        )}
      </div>
    </Card>
  );
}

/** The browser extension that keeps YouTube cookies current (shown once it's installed). */
function ExtensionRow() {
  const [ext, link] = useExtension();
  const [busy, setBusy] = useState(false);
  if (!ext.present) return null;
  return (
    <div className="flex items-center justify-between gap-3 text-sm">
      <div className="min-w-0">
        <div className="flex items-center gap-1.5">
          Browser extension
          <InfoTip text="Sends this browser's YouTube sign-in to the server whenever it changes, so YouTube downloads keep working without pasting cookies." />
        </div>
        <div className={cn("text-xs", ext.error ? "text-red-400" : "text-muted")}>
          {ext.error ?? (!ext.linked ? "Not linked" : ext.syncedAt ? `Cookies sent ${relativeTime(ext.syncedAt)}` : "Linked")}
        </div>
      </div>
      <Button
        size="sm"
        variant={ext.linked ? "ghost" : "primary"}
        loading={busy}
        onClick={async () => {
          setBusy(true);
          try {
            await link();
          } finally {
            setBusy(false);
          }
        }}
      >
        {ext.linked ? "Link again" : "Link"}
      </Button>
    </div>
  );
}

/** This app lends its connection to the server's YouTube downloads (stored on this device). */
function ShareConnectionSwitch() {
  const on = useUi((s) => s.shareConnection);
  return (
    <Switch
      checked={on}
      onChange={(v) => useUi.getState().setShareConnection(v)}
      label={
        <span className="flex items-center gap-1.5">
          Download from YouTube through this device
          <InfoTip text="YouTube asks servers in datacenters to sign in. While this app is open, the server's YouTube downloads go through this device's internet connection instead (Wi-Fi only on phones). Only YouTube and Google are reached this way." />
        </span>
      }
    />
  );
}

function AppearanceSection() {
  const scale = useUi((s) => s.uiScale);
  return (
    <Card id="appearance" title="Appearance">
      <div>
        <div className="mb-1 flex justify-between text-sm">
          <span>Interface size</span>
          <span className="text-muted">{Math.round(scale * 100)}%</span>
        </div>
        <Slider label="Interface size" min={75} max={200} step={5} value={Math.round(scale * 100)} onChange={(v) => useUi.getState().setUiScale(v / 100)} />
        {scale !== 1 && (
          <Button size="sm" variant="ghost" className="mt-2" onClick={() => useUi.getState().setUiScale(1)}>
            Reset to 100%
          </Button>
        )}
      </div>
    </Card>
  );
}

function PlaybackSection({ settings }: { settings?: Settings }) {
  const normalize = usePlayer((s) => s.normalize);
  const endlessOnline = usePlayer((s) => s.endlessOnline);
  const crossfade = usePlayer((s) => s.crossfadeSec);
  const youtubeEmbed = usePlayer((s) => s.youtubeEmbed);
  const save = useSaveSettings();
  const [pb, setPb] = useState<PlaybackSettings | null>(settings?.playback ?? null);
  useEffect(() => setPb(settings?.playback ?? null), [settings]);
  const codecs = supportedCodecs();
  return (
    <Card id="playback" title="Playback" description={`This browser can decode ${codecs.join(", ") || "unknown formats"}; other formats are transcoded by the server.`}>
      <div className="space-y-3">
        <Switch
          checked={normalize}
          onChange={(v) => usePlayer.getState().setNormalize(v)}
          label="Loudness normalisation"
          description="Evens out volume between songs using ReplayGain-style analysis (EBU R128)."
        />
        <div>
          <div className="mb-1 flex justify-between text-sm">
            <span>Endless play: music you don't have</span>
            <span className="text-muted">{Math.round(endlessOnline * 100)}%</span>
          </div>
          <Slider
            label="Share of music you don't have in endless play"
            min={0}
            max={100}
            step={5}
            value={Math.round(endlessOnline * 100)}
            onChange={(v) => usePlayer.getState().setEndlessOnline(v / 100)}
          />
        </div>
        <div>
          <div className="mb-1 flex justify-between text-sm">
            <span className="flex items-center gap-1.5">
              Crossfade
              <InfoTip text="Albums play gaplessly when crossfade is off. This setting is per browser." />
            </span>
            <span className="text-muted">{crossfade ? `${crossfade} s` : "Off (gapless)"}</span>
          </div>
          <Slider label="Crossfade seconds" min={0} max={12} step={1} value={crossfade} onChange={(v) => usePlayer.getState().setCrossfade(v)} />
        </div>
        <Switch
          checked={youtubeEmbed}
          onChange={(v) => usePlayer.getState().setYoutubeEmbed(v)}
          label="Instant YouTube playback"
          description="Plays YouTube songs in YouTube's own player, hidden. They start right away, without normalisation or crossfade. Videos YouTube won't embed play through the server instead, which takes a few seconds to start. Turn off to always use the server. Per browser."
        />
      </div>
      {pb && (
        <div className="mt-5 border-t border-line pt-4">
          <h3 className="mb-3 text-sm font-semibold">Server transcoding</h3>
          <div className="grid gap-3 sm:grid-cols-4">
            <Field label="Codec">
              <Select value={pb.transcode_codec} onChange={(e) => setPb({ ...pb, transcode_codec: e.target.value })}>
                <option value="opus">Opus</option>
                <option value="aac">AAC</option>
                <option value="mp3">MP3</option>
              </Select>
            </Field>
            {(["high_kbps", "medium_kbps", "low_kbps"] as const).map((k) => (
              <Field key={k} label={`${k.split("_")[0]} kbps`}>
                <TextInput inputMode="numeric" value={pb[k]} onChange={(e) => setPb({ ...pb, [k]: Number(e.target.value) || 0 })} />
              </Field>
            ))}
          </div>
          <Button className="mt-3" variant="primary" disabled={JSON.stringify(pb) === JSON.stringify(settings?.playback)} onClick={() => void save({ playback: pb })}>
            Save transcoding
          </Button>
        </div>
      )}
    </Card>
  );
}

function LibrarySection({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const [lib, setLib] = useState<LibrarySettings>(s.library);
  useEffect(() => setLib(s.library), [s.library]);
  const dirty = JSON.stringify(lib) !== JSON.stringify(s.library);
  const move = (i: number, d: number) => {
    const p = [...lib.source_priority];
    [p[i], p[i + d]] = [p[i + d], p[i]];
    setLib({ ...lib, source_priority: p });
  };
  const all: RemoteProvider[] = ["bandcamp", "soundcloud", "youtube"];
  const missing = all.filter((p) => !lib.source_priority.includes(p));
  return (
    <Card id="library" title="Library" description="How new music is identified and where it's fetched from.">
      <div className="space-y-4">
        <Switch
          checked={lib.online_metadata}
          onChange={(v) => setLib({ ...lib, online_metadata: v })}
          label="Look up metadata online"
          description="Artist info and images, genres, discographies and album identification from MusicBrainz, Wikipedia, Deezer, Last.fm and others. When off, these services are only contacted when you click Identify or Refresh."
        />
        <Switch
          checked={lib.auto_identify}
          disabled={!lib.online_metadata}
          onChange={(v) => setLib({ ...lib, auto_identify: v })}
          label="Identify new albums automatically"
          description="Match against MusicBrainz as soon as music arrives."
        />
        {canShareConnection() ? <ShareConnectionSwitch /> : <ExtensionRow />}
        <div>
          <div className="mb-1 flex justify-between text-sm">
            <span className="flex items-center gap-1.5">
              Apply matches automatically at
              <InfoTip text="Below this, albums land in Metadata review." />
            </span>
            <span className="text-muted">{Math.round(lib.auto_apply_threshold * 100)}% or better</span>
          </div>
          <Slider
            label="Auto-apply threshold"
            min={0.5}
            max={1}
            step={0.01}
            value={lib.auto_apply_threshold}
            onChange={(v) => setLib({ ...lib, auto_apply_threshold: v })}
          />
        </div>
        <div>
          <div className="mb-1 text-xs font-medium tracking-wide text-muted uppercase">Source priority</div>
          <ol className="space-y-1">
            {lib.source_priority.map((p, i) => (
              <li key={p} className="flex items-center gap-2 rounded-lg border border-line px-3 py-1.5 text-sm">
                <span className="w-5 text-muted">{i + 1}.</span>
                <span className="flex-1">{providerLabel(p)}</span>
                <IconButton size="sm" label="Move up" disabled={i === 0} onClick={() => move(i, -1)}>
                  <ArrowUp className="size-3.5" />
                </IconButton>
                <IconButton size="sm" label="Move down" disabled={i === lib.source_priority.length - 1} onClick={() => move(i, 1)}>
                  <ArrowDown className="size-3.5" />
                </IconButton>
                <IconButton size="sm" label="Remove" onClick={() => setLib({ ...lib, source_priority: lib.source_priority.filter((x) => x !== p) })}>
                  <Trash2 className="size-3.5" />
                </IconButton>
              </li>
            ))}
          </ol>
          {missing.length > 0 && (
            <div className="mt-1 flex gap-3 text-xs">
              {missing.map((p) => (
                <button key={p} type="button" className="text-accent hover:underline" onClick={() => setLib({ ...lib, source_priority: [...lib.source_priority, p] })}>
                  + {providerLabel(p)}
                </button>
              ))}
            </div>
          )}
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Download format" hint="“Best” keeps the original stream (Opus/AAC) without re-encoding.">
            <Select value={lib.download_format} onChange={(e) => setLib({ ...lib, download_format: e.target.value })}>
              <option value="best">Best (original)</option>
              <option value="opus">Opus</option>
              <option value="m4a">M4A / AAC</option>
              <option value="mp3">MP3</option>
            </Select>
          </Field>
          <Field label="Refresh discographies after (days)">
            <TextInput
              inputMode="numeric"
              value={lib.discography_refresh_days}
              onChange={(e) => setLib({ ...lib, discography_refresh_days: Number(e.target.value) || 0 })}
            />
          </Field>
        </div>
        <Switch
          checked={lib.discography_find_sources}
          onChange={(v) => setLib({ ...lib, discography_find_sources: v })}
          label="Look for missing releases on YouTube, SoundCloud and Bandcamp"
        />
        <Switch checked={lib.fetch_artist_images} onChange={(v) => setLib({ ...lib, fetch_artist_images: v })} label="Fetch artist images" />
        <Button variant="primary" disabled={!dirty} onClick={() => void save({ library: lib })}>
          Save library settings
        </Button>
      </div>
    </Card>
  );
}

function RadioSection({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const [w, setW] = useState<RadioWeights>(s.radio_defaults);
  useEffect(() => setW(s.radio_defaults), [s.radio_defaults]);
  const dirty = JSON.stringify(w) !== JSON.stringify(s.radio_defaults);
  return (
    <Card id="radio" title="Radio defaults" description="Default feature weights for radios and mixes (0 = ignore, 1 = normal, 2 = double emphasis).">
      <div className="space-y-2">
        {(Object.keys(FEATURE_LABELS) as (keyof RadioWeights)[]).map((k) => (
          <div key={k} className="grid grid-cols-[150px_1fr_40px] items-center gap-3" title={FEATURE_LABELS[k].help}>
            <span className="text-sm">{FEATURE_LABELS[k].label}</span>
            <Slider label={FEATURE_LABELS[k].label} min={0} max={2} step={0.05} value={w[k]} onChange={(v) => setW({ ...w, [k]: v })} />
            <span className="text-right font-mono text-xs text-muted">{w[k].toFixed(2)}</span>
          </div>
        ))}
      </div>
      <div className="mt-4 flex gap-2">
        <Button variant="primary" disabled={!dirty} onClick={() => void save({ radio_defaults: w })}>
          Save weights
        </Button>
        <Button variant="ghost" icon={<RotateCcw className="size-4" />} disabled={!dirty} onClick={() => setW(s.radio_defaults)}>
          Reset
        </Button>
      </div>
    </Card>
  );
}

function OfflineSection() {
  const [confirm, setConfirm] = useState(false);
  const [usage, setUsage] = useState<string | null>(null);
  useEffect(() => {
    void navigator.storage?.estimate?.().then((e) => setUsage(`${formatBytes(e.usage ?? 0)} of ${formatBytes(e.quota ?? 0)}`));
  }, []);
  return (
    <Card
      id="offline"
      title="Offline & storage"
      description="Jammie keeps a copy of your library index on this device so browsing, ratings and playlists work offline; changes sync when you reconnect."
    >
      <p className="mb-3 text-sm text-muted">Browser storage used: {usage ?? "unknown"}.</p>
      <div className="flex flex-wrap gap-2">
        <Button
          onClick={async () => {
            const ok = (await navigator.storage?.persist?.()) ?? false;
            if (ok) toast.success("Storage is persistent — the browser won't evict your downloads");
            else toast("The browser declined persistent storage");
          }}
        >
          Make storage persistent
        </Button>
        <Button variant="ghost" icon={<Trash2 className="size-4" />} onClick={() => setConfirm(true)}>
          Reset local data
        </Button>
      </div>
      <ConfirmDialog
        open={confirm}
        onClose={() => setConfirm(false)}
        title="Reset local data?"
        message="Deletes the offline library index, downloads and any unsynced changes on this device, then reloads."
        confirmLabel="Reset"
        danger
        onConfirm={async () => {
          await resetLocalData();
          window.location.reload();
        }}
      />
    </Card>
  );
}

function AdminSection() {
  const backups = useQuery({ queryKey: qk.backups, queryFn: api.admin.backups });
  const run = async (fn: () => Promise<unknown>, ok: string) => {
    try {
      await fn();
      toast.success(ok);
      void backups.refetch();
    } catch (e) {
      toast.error(errorMessage(e));
    }
  };
  return (
    <Card id="admin" title="Maintenance">
      <div className="flex flex-wrap gap-2">
        <Button onClick={() => void run(api.admin.reindex, "Rebuilding the search index")}>Rebuild search index</Button>
        <Button onClick={() => void run(api.admin.rescanQuality, "Re-scanning audio quality")}>Re-scan quality & loudness</Button>
        <Button onClick={() => void run(api.metadata.identifyAll, "Identifying unmatched albums")}>Identify unmatched albums</Button>
        <Button variant="primary" onClick={() => void run(api.admin.backup, "Backup created")}>
          Back up database now
        </Button>
      </div>
      {backups.data && backups.data.length > 0 && (
        <div className="mt-4">
          <h3 className="mb-2 text-sm font-semibold">Backups</h3>
          <ul className="space-y-1 text-sm">
            {backups.data.map((b) => (
              <li key={b.key} className="flex gap-3">
                <span className="min-w-0 flex-1 truncate font-mono text-xs">{b.key}</span>
                <span className="text-xs text-muted">{formatBytes(b.size)}</span>
                <span className="text-xs text-muted">{formatDateTime(b.created_at)}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </Card>
  );
}

function AboutSection() {
  const server = useAuth((s) => s.server);
  const features = server?.features;
  return (
    <Card id="about" title="About">
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
        <dt className="text-muted">Server</dt>
        <dd>
          {server?.name ?? "—"} {server ? `v${server.version}` : ""}
        </dd>
        <dt className="text-muted">Storage</dt>
        <dd>{features?.storage ?? "—"}</dd>
        <dt className="text-muted">Features</dt>
        <dd className="flex flex-wrap gap-1">
          {features &&
            (Object.entries(features) as [string, unknown][])
              .filter(([, v]) => typeof v === "boolean")
              .map(([k, v]) => (
                <Badge key={k} className={v ? "bg-emerald-400/15 text-emerald-300" : "bg-white/5 text-white/40"}>
                  {k.replace(/_/g, " ")}
                </Badge>
              ))}
        </dd>
      </dl>
    </Card>
  );
}
