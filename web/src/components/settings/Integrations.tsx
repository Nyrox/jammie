import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocation, useNavigate } from "react-router";
import { AlertTriangle, Check, Copy, ExternalLink, FileUp, LogOut, RefreshCw } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { AuthUrl, DiscordMode, RedirectUris, RemoteTrack, Settings } from "@/api/types";
import { formatDateTime } from "@/lib/format";
import { useAuth } from "@/stores/auth";
import { Button } from "@/components/ui/Button";
import { Field, Switch, TextInput } from "@/components/ui/Inputs";
import { InfoTip } from "@/components/ui/InfoTip";
import { Badge, Tabs } from "@/components/ui/Misc";
import { callbackOutcome, cookiesTxtProblem, inspectCookiesTxt, redirectUriProblem, withoutCallbackParams, type OauthService } from "./oauth";
import { Card, useSaveSettings } from "./shared";
const toast = toastFor("library");

// ------------------------------------------------------------------------------------------------
// Building blocks

function Secret({
  label,
  set,
  onSave,
  hint,
}: {
  label: string;
  set: boolean;
  onSave: (v: string) => Promise<boolean>;
  hint?: ReactNode;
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
        <TextInput type="password" autoComplete="off" value={v} onChange={(e) => setV(e.target.value)} placeholder={set ? "•••••••• (unchanged)" : ""} />
        <Button
          disabled={!v.trim()}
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

function PlainSetting({ label, initial, onSave, hint }: { label: string; initial: string; onSave: (v: string) => void; hint?: ReactNode }) {
  const [v, setV] = useState(initial);
  useEffect(() => setV(initial), [initial]);
  return (
    <div className="flex items-end gap-2">
      <Field label={label} className="flex-1" hint={hint}>
        <TextInput value={v} onChange={(e) => setV(e.target.value)} autoComplete="off" spellCheck={false} />
      </Field>
      <Button disabled={v.trim() === initial} onClick={() => onSave(v.trim())}>
        Save
      </Button>
    </div>
  );
}

/** Run an integration's server-side check and toast the result. */
async function runTest(name: string): Promise<void> {
  try {
    const r = await api.integrations.test(name);
    if (r.ok) toast.success(r.message);
    else toast.error(r.message);
  } catch (e) {
    toast.error(errorMessage(e));
  }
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
        await runTest(name);
        setBusy(false);
      }}
    >
      Test
    </Button>
  );
}

function Integration({ name, title, about, children, status }: { name: string; title: string; about?: string; children: ReactNode; status?: ReactNode }) {
  return (
    <div id={`integration-${name}`} className="scroll-mt-20 rounded-xl border border-line p-4">
      <div className="mb-3 flex items-center gap-2">
        <h3 className="flex flex-1 items-center gap-2 font-semibold">
          {title}
          {about && <InfoTip text={about} />}
        </h3>
        {status}
        <TestButton name={name} />
      </div>
      <div className="space-y-3">{children}</div>
    </div>
  );
}

function A({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a href={href} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-0.5 text-accent hover:underline">
      {children}
      <ExternalLink className="size-3" />
    </a>
  );
}

/** Numbered setup instructions, collapsible once the integration works. */
function Steps({ children, open = true, summary = "How to set it up" }: { children: ReactNode; open?: boolean; summary?: string }) {
  return (
    <details open={open} className="rounded-lg bg-white/4 px-3 py-2 text-sm">
      <summary className="cursor-pointer text-muted select-none">{summary}</summary>
      <ol className="mt-2 list-decimal space-y-1.5 pl-5 text-white/85">{children}</ol>
    </details>
  );
}

function Advanced({ children, summary = "Advanced" }: { children: ReactNode; summary?: string }) {
  return (
    <details className="text-sm">
      <summary className="cursor-pointer text-muted select-none">{summary}</summary>
      <div className="mt-3 space-y-3">{children}</div>
    </details>
  );
}

function ConnectedBadge({ name }: { name: string }) {
  return <Badge className="bg-emerald-400/15 text-emerald-300">{name}</Badge>;
}

/** The exact redirect URI to register with a service, with a copy button and known problems. */
function RedirectUri({ service, uris }: { service: OauthService; uris: RedirectUris | undefined }) {
  if (!uris) return <span className="text-muted">loading…</span>;
  const uri = uris[service];
  const problem = redirectUriProblem(service, uri);
  return (
    <span className="mt-1 block space-y-1">
      <span className="flex gap-2">
        <TextInput readOnly value={uri} className="font-mono text-xs" onFocus={(e) => e.currentTarget.select()} aria-label={`${service} redirect URI`} />
        <Button
          size="sm"
          variant="outline"
          icon={<Copy className="size-3.5" />}
          onClick={() =>
            void navigator.clipboard?.writeText(uri).then(
              () => toast.success("Redirect URI copied"),
              () => toast.error("Couldn't copy; select the text instead"),
            )
          }
        >
          Copy
        </Button>
      </span>
      {problem && (
        <span className="flex items-start gap-1.5 text-xs text-amber-300">
          <AlertTriangle className="mt-0.5 size-3.5 shrink-0" />
          {problem}
        </span>
      )}
      {!uris.from_public_url && (
        <span className="block text-xs text-faint">
          Based on the address you opened Jammie with. Open Jammie the same way when connecting, or set JAMMIE_PUBLIC_URL on the server so it never changes.
        </span>
      )}
    </span>
  );
}

/** Send the browser to the service's consent page. */
async function startSignIn(getUrl: () => Promise<AuthUrl>): Promise<void> {
  try {
    const { url } = await getUrl();
    window.location.assign(url);
  } catch (e) {
    toast.error(errorMessage(e));
  }
}

function useRefreshSettings() {
  const qc = useQueryClient();
  return async () => {
    await qc.invalidateQueries({ queryKey: qk.settings });
    void useAuth.getState().refreshServer();
  };
}

/** "Connected as X" with a Disconnect button (and extra actions). */
function AccountRow({
  account,
  label,
  disconnect,
  children,
}: {
  account: { name: string; connected_at?: number | null };
  label: string;
  disconnect: () => Promise<void>;
  children?: ReactNode;
}) {
  const refresh = useRefreshSettings();
  const [busy, setBusy] = useState(false);
  return (
    <div className="flex flex-wrap items-center gap-2 rounded-lg bg-emerald-400/8 px-3 py-2 text-sm">
      <Check className="size-4 text-emerald-300" />
      <span className="flex-1">
        Connected as <span className="font-semibold">{account.name}</span>
        {account.connected_at ? <span className="text-muted"> · since {formatDateTime(account.connected_at)}</span> : null}
      </span>
      {children}
      <Button
        size="sm"
        variant="ghost"
        loading={busy}
        icon={<LogOut className="size-4" />}
        onClick={async () => {
          setBusy(true);
          try {
            await disconnect();
            toast.success(`${label} disconnected`);
            await refresh();
          } catch (e) {
            toast.error(errorMessage(e));
          } finally {
            setBusy(false);
          }
        }}
      >
        Disconnect
      </Button>
    </div>
  );
}

/** Toast the result of a sign-in callback (`?spotify=connected`, `?lastfm=error&reason=…`). */
function useCallbackToast() {
  const loc = useLocation();
  const navigate = useNavigate();
  const refresh = useRefreshSettings();
  const handled = useRef("");
  useEffect(() => {
    const outcome = callbackOutcome(loc.search);
    if (!outcome || handled.current === loc.search) return;
    handled.current = loc.search;
    if (outcome.ok) toast.success(outcome.message);
    else toast.error(outcome.message, { duration: 10_000 });
    void refresh();
    navigate({ pathname: loc.pathname, search: withoutCallbackParams(loc.search), hash: loc.hash }, { replace: true });
    document.getElementById(`integration-${outcome.service}`)?.scrollIntoView({ block: "center" });
  }, [loc.search]); // eslint-disable-line react-hooks/exhaustive-deps
}

// ------------------------------------------------------------------------------------------------
// Services

function SpotifyIntegration({ s, uris }: { s: Settings; uris: RedirectUris | undefined }) {
  const save = useSaveSettings();
  const sp = s.integrations.spotify;
  return (
    <Integration
      name="spotify"
      title="Spotify"
      status={sp.account ? <ConnectedBadge name={sp.account.name} /> : <span className="text-xs text-muted">discovery & matching only</span>}
     about="Search, artist pages and playlist import. Audio always comes from another provider.">
      {sp.account ? (
        <AccountRow account={sp.account} label="Spotify" disconnect={api.integrations.spotifyDisconnect} />
      ) : (
        <Steps open={!sp.client_id}>
          <li>
            Open the <A href="https://developer.spotify.com/dashboard">Spotify developer dashboard</A> and create an app (any name). Select “Web API”.
          </li>
          <li>
            Add this Redirect URI to the app and save:
            <RedirectUri service="spotify" uris={uris} />
          </li>
          <li>Copy the app's Client ID into the field below. The client secret isn't needed.</li>
          <li>Click “Connect Spotify” and approve access.</li>
        </Steps>
      )}
      <PlainSetting
        label="Client ID"
        initial={sp.client_id ?? ""}
        onSave={(v) => void save({ spotify_client_id: v })}
        hint={sp.account ? "Changing it disconnects the account (tokens belong to the app)." : undefined}
      />
      {!sp.account && (
        <Button variant="primary" icon={<ExternalLink className="size-4" />} disabled={!sp.client_id} onClick={() => void startSignIn(api.integrations.spotifyAuthUrl)}>
          Connect Spotify
        </Button>
      )}
      <Advanced summary="Without an account (client secret)">
        <Secret
          label="Client secret (optional)"
          set={sp.client_secret_set}
          onSave={(v) => save({ spotify_client_secret: v })}
          hint="App-only access to the public catalog, used when no account is connected. Private playlists need a connected account."
        />
      </Advanced>
    </Integration>
  );
}

function SoundcloudIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const set = s.integrations.soundcloud.oauth_token_set;
  return (
    <Integration name="soundcloud" title="SoundCloud" status={set ? <ConnectedBadge name="Account connected" /> : null} about="Search, artist pages, playback and downloads work without any setup. Connecting your account adds your likes and private playlists. SoundCloud has no sign-in for apps, so this is a one-time paste of your session token.">
      <Steps open={!set} summary="Connect your account (optional)">
        <li>
          Sign in at <A href="https://soundcloud.com/signin">soundcloud.com</A>.
        </li>
        <li>Open the developer tools (F12) → Application (Chrome, Edge) or Storage (Firefox) → Cookies → https://soundcloud.com.</li>
        <li>Copy the value of the cookie named “oauth_token” and paste it below. Jammie checks it right away and shows your account.</li>
      </Steps>
      <Secret
        label="Session token (oauth_token cookie)"
        set={set}
        onSave={async (v) => {
          const ok = await save({ soundcloud_oauth_token: v }, v ? "Token saved" : "Account disconnected");
          if (ok && v) await runTest("soundcloud");
          return ok;
        }}
        hint="Valid until you sign out of soundcloud.com. Remove it to disconnect."
      />
    </Integration>
  );
}

function LastfmIntegration({ s, uris }: { s: Settings; uris: RedirectUris | undefined }) {
  const save = useSaveSettings();
  const lf = s.integrations.lastfm;
  return (
    <Integration name="lastfm" title="Last.fm" status={lf.username ? <ConnectedBadge name={lf.username} /> : null} about="Scrobbling, loved-track sync, tags and similar artists.">
      {lf.username ? (
        <AccountRow account={{ name: lf.username }} label="Last.fm" disconnect={api.integrations.lastfmDisconnect}>
          <Button
            size="sm"
            icon={<RefreshCw className="size-4" />}
            onClick={() =>
              void api.integrations.lastfmSync().then(
                () => toast.success("Syncing with Last.fm"),
                (e: unknown) => toast.error(errorMessage(e)),
              )
            }
          >
            Sync now
          </Button>
        </AccountRow>
      ) : (
        <Steps open={!lf.api_key || !lf.api_secret_set}>
          <li>
            Create an API account at <A href="https://www.last.fm/api/account/create">last.fm/api/account/create</A> (any application name).
          </li>
          <li>
            The callback URL there is optional; Jammie sends its own:
            <RedirectUri service="lastfm" uris={uris} />
          </li>
          <li>Copy the API key and the shared secret into the fields below.</li>
          <li>Click “Connect Last.fm” and allow access.</li>
        </Steps>
      )}
      <PlainSetting label="API key" initial={lf.api_key ?? ""} onSave={(v) => void save({ lastfm_api_key: v })} />
      <Secret label="Shared secret" set={lf.api_secret_set} onSave={(v) => save({ lastfm_api_secret: v })} />
      {!lf.username && (
        <Button
          variant="primary"
          icon={<ExternalLink className="size-4" />}
          disabled={!lf.api_key || !lf.api_secret_set}
          onClick={() => void startSignIn(api.integrations.lastfmAuthUrl)}
        >
          Connect Last.fm
        </Button>
      )}
      <Switch checked={lf.scrobble} onChange={(v) => void save({ lastfm_scrobble: v })} label="Scrobble plays" />
      <Switch checked={lf.sync_loved} onChange={(v) => void save({ lastfm_sync_loved: v })} label="Sync loved tracks both ways" />
    </Integration>
  );
}

function YoutubeIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const features = useAuth((st) => st.server?.features);
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const set = s.integrations.youtube.cookies_set;
  const upload = async (file: File) => {
    if (file.size > 2 * 1024 * 1024) {
      toast.error("That file is too large for a cookies.txt.");
      return;
    }
    const text = await file.text();
    const summary = inspectCookiesTxt(text);
    const problem = cookiesTxtProblem(summary);
    if (problem) {
      toast.error(problem);
      return;
    }
    setBusy(true);
    await save({ youtube_cookies: text }, `Saved ${summary.youtube} YouTube cookies`);
    setBusy(false);
  };
  return (
    <Integration name="youtube" title="YouTube" status={features?.ytdlp_version ? <Badge>yt-dlp {features.ytdlp_version}</Badge> : null} about="Works without an account. YouTube has no sign-in for apps like Jammie, so cookies are the only way to use your account.">
      <Steps open={false} summary="Optional: use your YouTube cookies (age-restricted videos, “confirm you're not a bot”)">
        <li>Open a private browser window and sign in to youtube.com.</li>
        <li>
          Export the cookies as cookies.txt with an extension such as “Get cookies.txt LOCALLY”, then close the private window (see the{" "}
          <A href="https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies">yt-dlp guide</A>).
        </li>
        <li>Upload the file here. Only youtube.com and google.com cookies are kept.</li>
      </Steps>
      <div className="flex flex-wrap items-center gap-2">
        <input
          ref={input}
          type="file"
          accept=".txt,text/plain"
          className="hidden"
          onChange={(e) => {
            const f = e.target.files?.[0];
            e.target.value = "";
            if (f) void upload(f);
          }}
        />
        <Button size="sm" icon={<FileUp className="size-4" />} loading={busy} onClick={() => input.current?.click()}>
          {set ? "Replace cookies.txt" : "Upload cookies.txt"}
        </Button>
        {set && (
          <>
            <span className="inline-flex items-center gap-1 text-xs text-emerald-300">
              <Check className="size-3" /> cookies set
            </span>
            <Button size="sm" variant="ghost" onClick={() => void save({ youtube_cookies: "" }, "Cookies removed")}>
              Remove
            </Button>
          </>
        )}
        <span className="flex-1" />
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
      </div>
    </Integration>
  );
}

function BandcampIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const bc = s.integrations.bandcamp;
  return (
    <Integration name="bandcamp" title="Bandcamp" status={bc.fan_username ? <ConnectedBadge name={bc.fan_username} /> : null} about="Search and streams work without an account. Your identity cookie adds your collection and lossless downloads of your purchases. Bandcamp has no sign-in for apps (and its login has a captcha), so this is a one-time paste.">
      <Steps open={!bc.identity_cookie_set}>
        <li>
          Log in at <A href="https://bandcamp.com/login">bandcamp.com</A>.
        </li>
        <li>Open the developer tools (F12) → Application (Chrome, Edge) or Storage (Firefox) → Cookies → https://bandcamp.com.</li>
        <li>Copy the value of the cookie named “identity” and paste it below. Jammie checks it right away and shows your fan name.</li>
      </Steps>
      <Secret
        label="Identity cookie"
        set={bc.identity_cookie_set}
        onSave={async (v) => {
          const ok = await save({ bandcamp_identity_cookie: v }, v ? "Cookie saved" : "Cookie removed");
          if (ok && v) {
            await runTest("bandcamp");
            void useAuth.getState().refreshServer();
          }
          return ok;
        }}
        hint="Valid until you log out of bandcamp.com. A whole “Cookie:” header works too."
      />
    </Integration>
  );
}

function DiscogsIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const set = s.integrations.discogs.token_set;
  return (
    <Integration name="discogs" title="Discogs" about="Styles, labels and cover art.">
      <Steps open={!set}>
        <li>
          Open <A href="https://www.discogs.com/settings/developers">discogs.com/settings/developers</A> (signed in).
        </li>
        <li>Click “Generate new token” and paste it below. “Test” shows the account it belongs to.</li>
      </Steps>
      <Secret
        label="Personal access token"
        set={set}
        onSave={async (v) => {
          const ok = await save({ discogs_token: v });
          if (ok && v) await runTest("discogs");
          return ok;
        }}
      />
    </Integration>
  );
}

function AcoustidIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const set = s.integrations.acoustid.api_key_set;
  return (
    <Integration name="acoustid" title="AcoustID" about="Audio fingerprint lookups for untagged files. AcoustID identifies the app, not you, so there's no account to connect.">
      <Steps open={!set}>
        <li>
          Register an application at <A href="https://acoustid.org/new-application">acoustid.org/new-application</A> (any name; you sign in with a Google or
          other account).
        </li>
        <li>Paste the application's API key below.</li>
      </Steps>
      <Secret label="API key" set={set} onSave={(v) => save({ acoustid_api_key: v })} />
    </Integration>
  );
}

function RymIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const r = s.integrations.rym;
  return (
    <Integration name="rym" title="RateYourMusic">
      <Switch
        checked={r.enabled}
        onChange={(v) => void save({ rym_enabled: v })}
        label="Look up genres on RateYourMusic"
        description="Opt-in. RYM has no API: this is a slow, cached scraper that may stop working at any time. MusicBrainz, Discogs and Last.fm genres are the fallback."
      />
      {r.enabled && (
        <>
          <Steps open={false} summary="Optional: your RYM cookie (if lookups are blocked)">
            <li>
              Open <A href="https://rateyourmusic.com">rateyourmusic.com</A> and pass any browser check.
            </li>
            <li>In the developer tools (F12) → Network, select a request to rateyourmusic.com and copy its “Cookie” request header.</li>
            <li>Paste it below.</li>
          </Steps>
          <Secret label="Session cookie (optional)" set={r.cookie_set} onSave={(v) => save({ rym_cookie: v })} />
          <PlainSetting
            label="Minimum seconds between requests"
            initial={String(r.min_interval_secs)}
            onSave={(v) => void save({ rym_min_interval_secs: Number(v) || r.min_interval_secs })}
          />
        </>
      )}
    </Integration>
  );
}

function DiscordIntegration({ s }: { s: Settings }) {
  const save = useSaveSettings();
  const d = s.integrations.discord;
  const [q, setQ] = useState("");
  const [deb, setDeb] = useState("");
  useEffect(() => {
    const t = setTimeout(() => setDeb(q.trim()), 300);
    return () => clearTimeout(t);
  }, [q]);
  const found = useQuery({
    queryKey: ["discord-song-search", deb],
    enabled: deb.length >= 2,
    queryFn: async () => (await api.remote.search({ q: deb, kinds: "track", limit: 6 })).results.flatMap((r) => r.tracks).slice(0, 8),
    staleTime: 5 * 60_000,
  });
  const pick = (t: RemoteTrack) => {
    setQ("");
    void save({ discord_custom: { title: t.title, artist: t.artist, album: t.album, image_url: t.artwork_url, duration_ms: t.duration_ms } });
  };
  return (
    <Integration name="discord" title="Discord" status={d.mode !== "off" && d.app_id ? <ConnectedBadge name={d.mode === "custom" ? "Custom song" : "On"} /> : null}>
      <Tabs<DiscordMode>
        tabs={[
          { value: "off", label: "Off" },
          { value: "on", label: "Show what's playing" },
          { value: "custom", label: "Show a song I choose" },
        ]}
        value={d.mode}
        onChange={(v) => void save({ discord_mode: v })}
      />
      {d.mode !== "off" && (
        <>
          <Steps open={!d.app_id}>
            <li>
              Open the <A href="https://discord.com/developers/applications">Discord Developer Portal</A> and sign in.
            </li>
            <li>
              Click <b>New Application</b> and name it what your profile should say you're listening to, e.g. <b>Jammie</b>.
            </li>
            <li>
              On its <b>General Information</b> page, copy the <b>Application ID</b> and paste it below.
            </li>
            <li>Keep the Discord desktop app running on this computer (and Activity Status on in Discord's settings).</li>
          </Steps>
          <PlainSetting label="Discord application ID" initial={d.app_id ?? ""} onSave={(v) => void save({ discord_app_id: v })} />
          {d.mode === "custom" && (
            <div className="space-y-2">
              {d.custom && (
                <div className="flex items-center gap-3 rounded-lg bg-white/5 p-2">
                  {d.custom.image_url && <img src={d.custom.image_url} alt="" className="size-10 rounded object-cover" />}
                  <span className="min-w-0">
                    <span className="block truncate text-sm">{d.custom.title}</span>
                    <span className="block truncate text-xs text-muted">{d.custom.artist}</span>
                  </span>
                </div>
              )}
              <Field label="Song to show">
                <TextInput value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search for a song" autoComplete="off" />
              </Field>
              {deb.length >= 2 && (
                <ul className="max-h-72 overflow-y-auto rounded-lg border border-line">
                  {(found.data ?? []).map((t) => (
                    <li key={`${t.provider}:${t.id}`}>
                      <button type="button" onClick={() => pick(t)} className="flex w-full items-center gap-3 p-2 text-left hover:bg-white/5">
                        {t.artwork_url ? <img src={t.artwork_url} alt="" className="size-9 rounded object-cover" /> : <span className="size-9 rounded bg-white/5" />}
                        <span className="min-w-0">
                          <span className="block truncate text-sm">{t.title}</span>
                          <span className="block truncate text-xs text-muted">{t.artist}</span>
                        </span>
                      </button>
                    </li>
                  ))}
                  {found.isFetching && <li className="p-2 text-xs text-muted">Searching…</li>}
                </ul>
              )}
            </div>
          )}
        </>
      )}
    </Integration>
  );
}

export function IntegrationsSection({ s }: { s: Settings }) {
  useCallbackToast();
  const uris = useQuery({ queryKey: ["integrations", "redirect-uris"], queryFn: api.integrations.redirectUris, staleTime: Infinity });
  return (
    <Card
      id="integrations"
      title="Integrations"
      description="Connect accounts with the service's own sign-in where it has one; otherwise paste a value once. Secrets are write-only: the server never sends them back."
    >
      <div className="space-y-4">
        <SpotifyIntegration s={s} uris={uris.data} />
        <SoundcloudIntegration s={s} />
        <LastfmIntegration s={s} uris={uris.data} />
        <YoutubeIntegration s={s} />
        <BandcampIntegration s={s} />
        <DiscogsIntegration s={s} />
        <AcoustidIntegration s={s} />
        <RymIntegration s={s} />
        <DiscordIntegration s={s} />
      </div>
    </Card>
  );
}
