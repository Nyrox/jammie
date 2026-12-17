import { useEffect, useRef } from "react";
import { useBackClose } from "@/lib/backStack";
import { useQuery } from "@tanstack/react-query";
import { ArrowRightLeft, Laptop, MonitorSpeaker, Pause, Play, Smartphone, SkipForward, X } from "lucide-react";
import { toastFor } from "@/lib/notify";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import { qk } from "@/api/queryClient";
import type { RemoteCommand, SessionInfo } from "@/api/types";
import { takeOver, transferTo } from "@/api/ws";
import { relativeTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useAuth } from "@/stores/auth";
import { usePlayer } from "@/stores/player";
import { useSessions } from "@/stores/sessions";
import { useUi } from "@/stores/ui";
import { Button, IconButton } from "@/components/ui/Button";
import { Cover, Empty } from "@/components/ui/Misc";
import { InfoTip } from "@/components/ui/InfoTip";
import { useDismiss } from "@/components/ui/hooks";
const toast = toastFor("playback");

function PlatformIcon({ platform }: { platform: string }) {
  if (platform === "android" || platform === "ios") return <Smartphone className="size-5" />;
  if (platform === "desktop") return <Laptop className="size-5" />;
  return <MonitorSpeaker className="size-5" />;
}

async function command(deviceId: string, cmd: RemoteCommand) {
  try {
    await api.sessions.command(deviceId, { command: cmd });
  } catch (e) {
    toast.error(errorMessage(e));
  }
}

function SessionCard({ s }: { s: SessionInfo }) {
  const playing = s.state?.playing;
  const np = s.now_playing;
  const npr = s.now_playing_remote;
  const hasLocal = usePlayer((p) => p.queue.items.length > 0);
  return (
    <li className="rounded-xl border border-line bg-surface-2 p-3">
      <div className="flex items-center gap-2">
        <PlatformIcon platform={s.platform} />
        <div className="min-w-0 flex-1">
          <div dir="auto" className="truncate text-sm font-semibold">
            {s.device_name}
          </div>
          <div className="text-xs text-muted">
            {s.online ? (playing ? "Playing" : "Idle") : `Offline · ${relativeTime(s.state?.updated_at)}`}
          </div>
        </div>
        <span className={cn("size-2 rounded-full", s.online ? "bg-emerald-400" : "bg-white/20")} />
      </div>
      {(np || npr) && (
        <div className="mt-3 flex items-center gap-3">
          <Cover hash={np?.cover} url={npr?.artwork_url} alt={np?.title ?? npr?.title ?? ""} size={64} className="size-10" rounded="rounded" />
          <div className="min-w-0 flex-1">
            <div dir="auto" className="truncate text-sm">
              {np?.title ?? npr?.title}
            </div>
            <div dir="auto" className="truncate text-xs text-muted">
              {np?.artist_credit ?? npr?.artist}
            </div>
          </div>
          {s.online && (
            <>
              <IconButton size="sm" label={playing ? "Pause" : "Play"} onClick={() => void command(s.device_id, { command: "toggle" })}>
                {playing ? <Pause className="size-4" /> : <Play className="size-4" />}
              </IconButton>
              <IconButton size="sm" label="Next" onClick={() => void command(s.device_id, { command: "next" })}>
                <SkipForward className="size-4" />
              </IconButton>
            </>
          )}
        </div>
      )}
      <div className="mt-3 flex flex-wrap gap-2">
        {s.state && s.state.queue.length > 0 && (
          <Button size="sm" variant="primary" onClick={() => void takeOver(s.device_id)}>
            Play here
          </Button>
        )}
        {s.online && hasLocal && (
          <Button
            size="sm"
            variant="outline"
            icon={<ArrowRightLeft className="size-3.5" />}
            onClick={() => void transferTo(s.device_id).then(() => toast.success(`Playing on ${s.device_name}`))}
          >
            Send my playback
          </Button>
        )}
      </div>
    </li>
  );
}

export function DevicesPanel() {
  const open = useUi((s) => s.devicesOpen);
  useBackClose(open, () => useUi.getState().setDevicesOpen(false));
  const myId = useAuth((s) => s.me?.device.id);
  const sessions = useSessions((s) => s.sessions);
  const { data } = useQuery({ queryKey: qk.sessions, queryFn: api.sessions.list, enabled: open, refetchInterval: open ? 15_000 : false });
  useEffect(() => {
    if (data) useSessions.getState().setAll(data);
  }, [data]);
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(ref, open, () => useUi.getState().setDevicesOpen(false), "[data-devices-toggle]");
  if (!open) return null;
  const others = Object.values(sessions)
    .filter((s) => s.device_id !== myId)
    .sort((a, b) => Number(b.online) - Number(a.online) || (b.state?.updated_at ?? 0) - (a.state?.updated_at ?? 0));
  return (
    <div
      ref={ref}
      role="dialog"
      aria-label="Devices"
      className="fixed right-2 bottom-24 z-40 w-[360px] max-w-[calc(100vw-1rem)] rounded-2xl border border-line bg-surface p-4 shadow-2xl"
    >
      <div className="mb-3 flex items-center">
        <h2 className="flex-1 font-semibold">Devices</h2>
        <IconButton size="sm" label="Close" onClick={() => useUi.getState().setDevicesOpen(false)}>
          <X className="size-4" />
        </IconButton>
      </div>
      <p className="mb-3 text-xs text-muted">
        This device: <span className="text-white">{useAuth.getState().me?.device.name}</span>
      </p>
      {others.length === 0 ? (
        <Empty
          compact
          title={
            <>
              No other devices <InfoTip text="Sign in on another device to control it from here." />
            </>
          }
        />
      ) : (
        <ul className="max-h-[60vh] space-y-2 overflow-y-auto">
          {others.map((s) => (
            <SessionCard key={s.device_id} s={s} />
          ))}
        </ul>
      )}
    </div>
  );
}
