// Android app, first start (or "Change server"): connect to Jammie on a computer, or run Jammie
// on this phone from the Syncthing-synced data folder.
import { useEffect, useState } from "react";
import { AudioLines, Laptop, Smartphone } from "lucide-react";
import { cn } from "@/lib/utils";
import { normalizeServer, serverOrigin, setAuthToken, setServerOrigin } from "@/lib/native";
import { DEFAULT_DATA_DIR, LOCAL_ORIGIN, LocalServer, ensureLocalServer, localConfig, saveLocalConfig, type LocalServerConfig, type LocalServerInfo } from "@/lib/localServer";
import { Button } from "@/components/ui/Button";
import { Field, TextInput } from "@/components/ui/Inputs";

type Mode = "remote" | "local";

export function ServerSetup({ onCancel }: { onCancel?: () => void }) {
  const current = serverOrigin();
  const [mode, setMode] = useState<Mode>(current === LOCAL_ORIGIN ? "local" : "remote");
  const [address, setAddress] = useState(current && current !== LOCAL_ORIGIN ? current.replace(/^http:\/\//, "") : "");
  const [cfg, setCfg] = useState<LocalServerConfig>(
    localConfig() ?? { dataDir: DEFAULT_DATA_DIR, s3Endpoint: "", s3Region: "", s3Bucket: "", s3Access: "", s3Secret: "" },
  );
  const [info, setInfo] = useState<LocalServerInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [inUseBy, setInUseBy] = useState<string | null>(null);

  useEffect(() => {
    LocalServer.info()
      .then(setInfo)
      .catch(() => setInfo({ available: false, running: false, storageGranted: false }));
  }, []);

  const switchTo = (origin: string) => {
    if (origin !== current) setAuthToken(null);
    setServerOrigin(origin);
    location.reload();
  };

  const connect = async () => {
    const origin = normalizeServer(address);
    if (!origin) return setError("Enter the computer's address, e.g. 192.168.1.20:8484");
    setBusy(true);
    setError(null);
    try {
      const r = await fetch(`${origin}/healthz`, { cache: "no-store" });
      if (!r.ok) throw new Error(String(r.status));
      saveLocalConfig(null);
      switchTo(origin);
    } catch {
      setError(`No Jammie at ${origin}. Is it running, and is this phone on the same network (or Tailscale)?`);
    } finally {
      setBusy(false);
    }
  };

  const runHere = async (force = false) => {
    setBusy(true);
    setError(null);
    setInUseBy(null);
    try {
      if (!info?.storageGranted) {
        const g = await LocalServer.requestStorage();
        if (!g.granted) throw new Error("Jammie needs “All files access” to read the Syncthing folder.");
        setInfo((i) => (i ? { ...i, storageGranted: true } : i));
      }
      saveLocalConfig(cfg);
      const r = await ensureLocalServer(force);
      if (r.inUseBy) {
        setInUseBy(r.inUseBy);
        return;
      }
      if (!r.ok) throw new Error(r.error ?? "The server didn't start");
      switchTo(LOCAL_ORIGIN);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const set = (k: keyof LocalServerConfig) => (e: React.ChangeEvent<HTMLInputElement>) => setCfg((c) => ({ ...c, [k]: e.target.value }));

  return (
    <div className="flex min-h-full items-start justify-center overflow-y-auto bg-[radial-gradient(ellipse_at_top,rgba(167,139,250,0.18),transparent_60%)] p-4 pt-[max(env(safe-area-inset-top),2rem)]">
      <div className="w-full max-w-md space-y-4">
        <div className="flex items-center gap-3">
          <div className="flex size-11 items-center justify-center rounded-xl bg-accent text-accent-fg">
            <AudioLines className="size-6" />
          </div>
          <h1 className="text-xl font-bold">Connect to Jammie</h1>
        </div>

        <div className="grid grid-cols-2 gap-2">
          {(
            [
              ["remote", "On my computer", <Laptop key="l" className="size-5" />],
              ["local", "On this phone", <Smartphone key="s" className="size-5" />],
            ] as const
          ).map(([m, label, icon]) => (
            <button
              key={m}
              type="button"
              aria-pressed={mode === m}
              onClick={() => setMode(m)}
              className={cn(
                "flex items-center justify-center gap-2 rounded-xl border p-3 text-sm font-semibold transition",
                mode === m ? "border-accent bg-accent/15 text-accent" : "border-line bg-surface hover:bg-white/5",
              )}
            >
              {icon}
              {label}
            </button>
          ))}
        </div>

        <div className="rounded-2xl border border-line bg-surface/90 p-5">
          {mode === "remote" ? (
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                void connect();
              }}
            >
              <Field label="Address" hint="Shown in Jammie on your computer under Settings → Devices. Away from home, use its Tailscale address.">
                <TextInput value={address} onChange={(e) => setAddress(e.target.value)} placeholder="192.168.1.20:8484" inputMode="url" autoCapitalize="off" autoCorrect="off" />
              </Field>
              <Button type="submit" variant="primary" size="lg" className="w-full" loading={busy}>
                Connect
              </Button>
            </form>
          ) : info && !info.available ? (
            <p className="text-sm text-muted">This build of the app doesn't include the server. Build it with the Android NDK installed (see docs/ANDROID.md).</p>
          ) : (
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                void runHere();
              }}
            >
              <Field label="Synced data folder" hint="The folder Syncthing keeps in sync with your computer's Jammie data folder (the one with jammie.db).">
                <TextInput value={cfg.dataDir} onChange={set("dataDir")} autoCapitalize="off" autoCorrect="off" />
              </Field>
              <Field label="S3 endpoint">
                <TextInput value={cfg.s3Endpoint} onChange={set("s3Endpoint")} placeholder="https://…" autoCapitalize="off" autoCorrect="off" required />
              </Field>
              <div className="grid grid-cols-2 gap-3">
                <Field label="Bucket">
                  <TextInput value={cfg.s3Bucket} onChange={set("s3Bucket")} autoCapitalize="off" autoCorrect="off" required />
                </Field>
                <Field label="Region">
                  <TextInput value={cfg.s3Region} onChange={set("s3Region")} placeholder="auto" autoCapitalize="off" autoCorrect="off" />
                </Field>
              </div>
              <Field label="Access key">
                <TextInput value={cfg.s3Access} onChange={set("s3Access")} autoCapitalize="off" autoCorrect="off" required />
              </Field>
              <Field label="Secret key">
                <TextInput type="password" value={cfg.s3Secret} onChange={set("s3Secret")} autoComplete="off" required />
              </Field>
              {inUseBy && (
                <div role="alert" className="space-y-2 rounded-lg bg-amber-500/10 px-3 py-2 text-sm text-amber-200">
                  <p>Jammie seems to be running on {inUseBy}. Running it on two devices at once corrupts the synced database: stop it there and let Syncthing finish first.</p>
                  <Button size="sm" variant="danger" onClick={() => void runHere(true)}>
                    Start here anyway
                  </Button>
                </div>
              )}
              <Button type="submit" variant="primary" size="lg" className="w-full" loading={busy}>
                Start Jammie on this phone
              </Button>
            </form>
          )}
          {error && (
            <p role="alert" className="mt-4 rounded-lg bg-red-500/10 px-3 py-2 text-sm text-red-300">
              {error}
            </p>
          )}
        </div>
        {onCancel && (
          <Button variant="ghost" className="w-full" onClick={onCancel}>
            Cancel
          </Button>
        )}
      </div>
    </div>
  );
}
