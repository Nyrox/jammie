// Android app, first start (or Settings → Server → Change): which Jammie server to use.
import { useState } from "react";
import { AudioLines } from "lucide-react";
import { normalizeServer, serverOrigin, setAuthToken, setServerOrigin } from "@/lib/native";
import { Button } from "@/components/ui/Button";
import { Field, TextInput } from "@/components/ui/Inputs";

export function ServerSetup({ onCancel }: { onCancel?: () => void }) {
  const current = serverOrigin();
  const [address, setAddress] = useState(current ? current.replace(/^https?:\/\//, "") : "jammie.pema.dev");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const connect = async () => {
    const origin = normalizeServer(address);
    if (!origin) return setError("Enter your Jammie's address, e.g. jammie.example.com");
    setBusy(true);
    setError(null);
    try {
      const r = await fetch(`${origin}/healthz`, { cache: "no-store" });
      if (!r.ok) throw new Error(String(r.status));
      if (origin !== current) setAuthToken(null);
      setServerOrigin(origin);
      location.reload();
    } catch {
      setError(`No Jammie answers at ${origin}.`);
      setBusy(false);
    }
  };

  return (
    <div className="flex min-h-full items-center justify-center bg-[radial-gradient(ellipse_at_top,rgba(167,139,250,0.18),transparent_60%)] p-4">
      <div className="w-full max-w-sm rounded-2xl border border-line bg-surface/90 p-8 shadow-2xl backdrop-blur">
        <div className="mb-6 flex items-center gap-3">
          <div className="flex size-11 items-center justify-center rounded-xl bg-accent text-accent-fg">
            <AudioLines className="size-6" />
          </div>
          <h1 className="text-xl font-bold">Connect to Jammie</h1>
        </div>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            void connect();
          }}
        >
          <Field label="Server address">
            <TextInput value={address} onChange={(e) => setAddress(e.target.value)} placeholder="jammie.example.com" inputMode="url" autoCapitalize="off" autoCorrect="off" autoFocus />
          </Field>
          {error && (
            <p role="alert" className="rounded-lg bg-red-500/10 px-3 py-2 text-sm text-red-300">
              {error}
            </p>
          )}
          <Button type="submit" variant="primary" size="lg" className="w-full" loading={busy}>
            Connect
          </Button>
          {onCancel && (
            <Button variant="ghost" className="w-full" onClick={onCancel}>
              Cancel
            </Button>
          )}
        </form>
      </div>
    </div>
  );
}
