import { useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, Check, ExternalLink, LogOut, Monitor, RotateCcw, Smartphone, Trash2 } from "lucide-react";
import { toast } from "sonner";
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
  SettingsPatch,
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
import { Field, Select, Slider, Switch, TextArea, TextInput } from "@/components/ui/Inputs";
import { Badge, ErrorState, Loading, PageHeader } from "@/components/ui/Misc";

const SECTIONS = [
  ["account", "Account"],
  ["devices", "Devices"],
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

function Card({ id, title, description, children }: { id: string; title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section id={id} className="mb-6 scroll-mt-20 rounded-2xl border border-line bg-surface p-5">
      <h2 className="text-lg font-bold">{title}</h2>
      {description ? <p className="mt-0.5 mb-4 text-sm text-muted">{description}</p> : <div className="mb-4" />}
      {children}
    </section>
  );
}

export function SettingsPage() {
  const offline = useOffline();
  const q = useQuery({ queryKey: qk.settings, queryFn: api.settings.get, enabled: !offline });
  useEffect(() => {
    if (window.location.hash) document.getElementById(window.location.hash.slice(1))?.scrollIntoView();
  }, [q.data]);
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
        <AccountSection />
        {!offline && <DevicesSection />}
        <PlaybackSection settings={q.data} />
        {offline ? (
          <p className="mb-6 text-sm text-muted">Server settings are available when you're online.</p>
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

function useSaveSettings() {
  const qc = useQueryClient();
  return async (patch: SettingsPatch, ok = "Saved"): Promise<boolean> => {
    try {
      const s = await api.settings.patch(patch);
      qc.setQueryData(qk.settings, s);
      void useAuth.getState().refreshServer();
      toast.success(ok);
      return true;
    } catch (e) {
      toast.error(errorMessage(e));
      return false;
    }
  };
}

function AccountSection() {
  const me = useAuth((s) => s.me);
  const [cur, setCur] = useState("");
  const [next, setNext] = useState("");
  const [busy, setBusy] = useState(false);
  return (
    <Card id="account" title="Account" description={me ? `Signed in as ${me.username} on ${me.device.name}.` : undefined}>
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

function PlaybackSection({ settings }: { settings?: Settings }) {
  const normalize = usePlayer((s) => s.normalize);
  const crossfade = usePlayer((s) => s.crossfadeSec);
  const save = useSaveSettings();
  const [pb, setPb] = useState<PlaybackSettings | null>(settings?.playback ?? null);
  useEffect(() => setPb(settings?.playback ?? null), [settings]);
  const codecs = supportedCodecs();
  return (
    <Card id="playback" title="Playback">
      <div className="space-y-3">
        <Switch
          checked={normalize}
          onChange={(v) => usePlayer.getState().setNormalize(v)}
          label="Loudness normalisation"
          description="Evens out volume between tracks using ReplayGain-style analysis (EBU R128)."
        />
        <div>
          <div className="mb-1 flex justify-between text-sm">
            <span>Crossfade</span>
            <span className="text-muted">{crossfade ? `${crossfade} s` : "Off (gapless)"}</span>
          </div>
          <Slider label="Crossfade seconds" min={0} max={12} step={1} value={crossfade} onChange={(v) => usePlayer.getState().setCrossfade(v)} />
          <p className="mt-1 text-xs text-muted">Albums play gaplessly when crossfade is off. This setting is per browser.</p>
        </div>
        <p className="text-xs text-muted">This browser can decode: {codecs.join(", ") || "unknown"}. Other formats are transcoded by the server.</p>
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
          <Button className="mt-3" size="sm" disabled={JSON.stringify(pb) === JSON.stringify(settings?.playback)} onClick={() => void save({ playback: pb })}>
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
          checked={lib.auto_identify}
          onChange={(v) => setLib({ ...lib, auto_identify: v })}
          label="Identify new albums automatically"
          description="Match against MusicBrainz as soon as music arrives."
        />
        <div>
          <div className="mb-1 flex justify-between text-sm">
            <span>Apply matches automatically at</span>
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
          <p className="mt-1 text-xs text-muted">Below this, albums land in Metadata review.</p>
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

function Secret({
  label,
  set,
  onSave,
  hint,
  multiline,
}: {
  label: string;
  set: boolean;
  onSave: (v: string) => Promise<boolean>;
  hint?: ReactNode;
  multiline?: boolean;
}) {
  const [v, setV] = useState("");
  return (
    <Field
      label={label}
      hint={hint}
      right={
        set ? (
          <span className="inline-flex items-center gap-1 text-emerald-300 normal-case">
            <Check className="size-3" /> set
          </span>
        ) : null
      }
    >
      <div className="flex gap-2">
        {multiline ? (
          <TextArea rows={3} value={v} onChange={(e) => setV(e.target.value)} placeholder={set ? "Replace…" : ""} className="font-mono text-xs" />
        ) : (
          <TextInput type="password" autoComplete="off" value={v} onChange={(e) => setV(e.target.value)} placeholder={set ? "•••••••• (unchanged)" : ""} />
        )}
        <Button
          disabled={!v}
          onClick={async () => {
            if (await onSave(v)) setV("");
          }}
        >
          Save
        </Button>
        {set && (
          <Button variant="ghost" onClick={() => void onSave("")}>
            Clear
          </Button>
        )}
      </div>
    </Field>
  );
}

function TestButton({ name }: { name: string }) {
  const [busy, setBusy] = useState(false);
  return (
    <Button
      size="sm"
      variant="outline"
      loading={busy}
      onClick={async () => {
        setBusy(true);
        try {
          const r = await api.integrations.test(name);
          if (r.ok) toast.success(r.message);
          else toast.error(r.message);
        } catch (e) {
          toast.error(errorMessage(e));
        } finally {
          setBusy(false);
        }
      }}
    >
      Test
    </Button>
  );
}

function Integration({ name, title, children, status }: { name: string; title: string; children: ReactNode; status?: ReactNode }) {
  return (
    <div className="rounded-xl border border-line p-4">
      <div className="mb-3 flex items-center gap-2">
        <h3 className="flex-1 font-semibold">{title}</h3>
        {status}
        <TestButton name={name} />
      </div>
      <div className="space-y-3">{children}</div>
    </div>
  );
}

function PlainSetting({ label, initial, onSave, hint }: { label: string; initial: string; onSave: (v: string) => void; hint?: ReactNode }) {
  const [v, setV] = useState(initial);
  useEffect(() => setV(initial), [initial]);
  return (
    <div className="flex items-end gap-2">
      <Field label={label} className="flex-1" hint={hint}>
        <TextInput value={v} onChange={(e) => setV(e.target.value)} />
      </Field>
      <Button disabled={v === initial} onClick={() => onSave(v)}>
        Save
      </Button>
    </div>
  );
}

function IntegrationsSection({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const features = useAuth((st) => st.server?.features);
  const i = s.integrations;
  return (
    <Card id="integrations" title="Integrations" description="Secrets are write-only: the server never sends them back.">
      <div className="space-y-4">
        <Integration name="youtube" title="YouTube" status={features?.ytdlp_version ? <Badge>yt-dlp {features.ytdlp_version}</Badge> : null}>
          <Secret
            label="Cookies (cookies.txt)"
            multiline
            set={i.youtube.cookies_set}
            onSave={(v) => save({ youtube_cookies: v })}
            hint="Optional. Helps with age-gated videos and rate limits."
          />
          <Button
            size="sm"
            variant="outline"
            onClick={async () => {
              try {
                const r = await api.integrations.ytdlpUpdate();
                if (r.ok) toast.success(r.message);
                else toast.error(r.message);
              } catch (e) {
                toast.error(errorMessage(e));
              }
            }}
          >
            Update yt-dlp
          </Button>
        </Integration>

        <Integration name="spotify" title="Spotify" status={<span className="text-xs text-muted">discovery & matching only</span>}>
          <PlainSetting label="Client ID" initial={i.spotify.client_id ?? ""} onSave={(v) => void save({ spotify_client_id: v })} />
          <Secret label="Client secret" set={i.spotify.client_secret_set} onSave={(v) => save({ spotify_client_secret: v })} />
        </Integration>

        <Integration name="soundcloud" title="SoundCloud">
          <PlainSetting
            label="Client ID (optional)"
            initial={i.soundcloud.client_id ?? ""}
            onSave={(v) => void save({ soundcloud_client_id: v })}
            hint="A public client id is discovered automatically when empty."
          />
          <Secret label="OAuth token (Go+ streams)" set={i.soundcloud.oauth_token_set} onSave={(v) => save({ soundcloud_oauth_token: v })} />
        </Integration>

        <Integration name="bandcamp" title="Bandcamp" status={i.bandcamp.fan_username ? <Badge>{i.bandcamp.fan_username}</Badge> : null}>
          <Secret
            label="Identity cookie"
            set={i.bandcamp.identity_cookie_set}
            onSave={(v) => save({ bandcamp_identity_cookie: v })}
            hint="The “identity” cookie of a logged-in bandcamp.com session — enables lossless downloads of your purchases."
          />
        </Integration>

        <Integration
          name="lastfm"
          title="Last.fm"
          status={i.lastfm.username ? <Badge className="bg-emerald-400/15 text-emerald-300">{i.lastfm.username}</Badge> : null}
        >
          <PlainSetting label="API key" initial={i.lastfm.api_key ?? ""} onSave={(v) => void save({ lastfm_api_key: v })} />
          <Secret label="API secret" set={i.lastfm.api_secret_set} onSave={(v) => save({ lastfm_api_secret: v })} />
          <div className="flex flex-wrap gap-2">
            {i.lastfm.username ? (
              <>
                <Button
                  size="sm"
                  onClick={() =>
                    void api.integrations.lastfmSync().then(
                      () => toast.success("Syncing with Last.fm"),
                      (e: unknown) => toast.error(errorMessage(e)),
                    )
                  }
                >
                  Sync now
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={async () => {
                    try {
                      await api.integrations.lastfmDisconnect();
                      await save({}, "Disconnected");
                    } catch (e) {
                      toast.error(errorMessage(e));
                    }
                  }}
                >
                  Disconnect
                </Button>
              </>
            ) : (
              <Button
                size="sm"
                variant="primary"
                icon={<ExternalLink className="size-4" />}
                disabled={!i.lastfm.api_key || !i.lastfm.api_secret_set}
                onClick={async () => {
                  try {
                    const { url } = await api.integrations.lastfmAuthUrl();
                    window.location.href = url;
                  } catch (e) {
                    toast.error(errorMessage(e));
                  }
                }}
              >
                Connect account
              </Button>
            )}
          </div>
          <Switch checked={i.lastfm.scrobble} onChange={(v) => void save({ lastfm_scrobble: v })} label="Scrobble plays" />
          <Switch checked={i.lastfm.sync_loved} onChange={(v) => void save({ lastfm_sync_loved: v })} label="Sync loved tracks both ways" />
        </Integration>

        <Integration name="acoustid" title="AcoustID">
          <Secret label="API key" set={i.acoustid.api_key_set} onSave={(v) => save({ acoustid_api_key: v })} hint="Audio fingerprint lookups for untagged files." />
        </Integration>

        <Integration name="discogs" title="Discogs">
          <Secret label="Personal access token" set={i.discogs.token_set} onSave={(v) => save({ discogs_token: v })} hint="Styles, labels and cover art from Discogs." />
        </Integration>

        <Integration name="rym" title="RateYourMusic">
          <Switch
            checked={i.rym.enabled}
            onChange={(v) => void save({ rym_enabled: v })}
            label="Look up genres on RateYourMusic"
            description="Opt-in. RYM has no API: this is a slow, cached scraper that may stop working at any time. MusicBrainz, Discogs and Last.fm genres are the fallback."
          />
          <Secret label="Session cookie (optional)" set={i.rym.cookie_set} onSave={(v) => save({ rym_cookie: v })} />
          <PlainSetting
            label="Minimum seconds between requests"
            initial={String(i.rym.min_interval_secs)}
            onSave={(v) => void save({ rym_min_interval_secs: Number(v) || i.rym.min_interval_secs })}
          />
        </Integration>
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
