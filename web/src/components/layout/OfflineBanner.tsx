import { CloudOff, RefreshCw } from "lucide-react";
import { useNet } from "@/stores/net";
import { syncNow } from "@/offline/sync";

export function OfflineBanner() {
  const online = useNet((s) => s.online);
  const reachable = useNet((s) => s.serverReachable);
  const outbox = useNet((s) => s.outboxCount);
  if (online && reachable) return null;
  return (
    <div role="status" className="flex items-center gap-2 bg-amber-500/15 px-4 py-1.5 text-xs text-amber-200">
      <CloudOff className="size-3.5" />
      <span className="flex-1">
        {online ? "Can't reach the server" : "You're offline"} — showing downloaded music.
        {outbox > 0 && ` ${outbox} change${outbox === 1 ? "" : "s"} will sync later.`}
      </span>
      <button
        type="button"
        className="inline-flex items-center gap-1 hover:text-white"
        onClick={() => {
          useNet.getState().setServerReachable(true);
          void syncNow();
        }}
      >
        <RefreshCw className="size-3" /> Retry
      </button>
    </div>
  );
}
