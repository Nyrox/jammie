// Websocket client: live job progress, library change notifications, sessions and remote control.
import { toastFor } from "@/lib/notify";
import type { ClientMessage, RemoteCommand, ServerMessage, TrackSummary } from "./types";
import { api } from "./endpoints";
import { invalidateEntities, queryClient } from "./queryClient";
import { wsUrl } from "./urls";
import { syncNow } from "@/offline/sync";
import { refreshPins } from "@/offline/downloads";
import { useAuth } from "@/stores/auth";
import { useJobs } from "@/stores/jobs";
import { useMatches } from "@/stores/matches";
import { useNet } from "@/stores/net";
import { entryFromTrack, usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { useSessions } from "@/stores/sessions";
import { debounce, throttle } from "@/lib/utils";
const toast = toastFor("playback");
const jobToast = toastFor("activity");

let socket: WebSocket | null = null;
let retry = 0;
let retryTimer: ReturnType<typeof setTimeout> | undefined;
let pingTimer: ReturnType<typeof setInterval> | undefined;
let stopped = false;
const pendingEntities = new Set<string>();

const flushInvalidations = debounce(() => {
  invalidateEntities([...pendingEntities]);
  pendingEntities.clear();
  void syncNow();
}, 600);

export function send(msg: ClientMessage): boolean {
  if (socket?.readyState === WebSocket.OPEN) {
    socket.send(JSON.stringify(msg));
    return true;
  }
  return false;
}

/** Apply a remote-control command to the local player. */
export async function executeCommand(cmd: RemoteCommand): Promise<void> {
  const p = usePlayer.getState();
  switch (cmd.command) {
    case "play":
      p.play();
      break;
    case "pause":
      p.pause();
      break;
    case "toggle":
      p.toggle();
      break;
    case "next":
      p.next();
      break;
    case "previous":
      p.previous();
      break;
    case "seek":
      p.seekTo(cmd.position_ms);
      break;
    case "set_volume":
      p.setVolume(cmd.volume);
      break;
    case "set_shuffle":
      p.setShuffle(cmd.shuffle);
      break;
    case "set_repeat":
      p.setRepeat(cmd.repeat);
      break;
    case "play_queue":
      p.playEntries(cmd.entries, cmd.index, null, cmd.position_ms);
      break;
    case "enqueue":
      p.enqueueEntries(cmd.entries, cmd.next ? "next" : "end");
      break;
    case "stop":
      p.pause();
      break;
    case "take_over":
      await takeOver(cmd.from_device_id, true);
      break;
  }
}

/** Continue another device's playback here; tells the other device to stop. */
export async function takeOver(fromDeviceId: string, autoplay = true): Promise<void> {
  const session = await api.sessions.get(fromDeviceId);
  if (!session.state || session.state.queue.length === 0) {
    toast("Nothing is playing on that device");
    return;
  }
  const tracks: TrackSummary[] = session.now_playing ? [session.now_playing] : [];
  usePlayer.getState().adopt(session.state, tracks, autoplay);
  try {
    await api.sessions.command(fromDeviceId, { command: { command: "stop" } });
  } catch {
    /* other device may be offline */
  }
  toast.success(`Playing here (from ${session.device_name})`);
}

/** Start playback on another device with the given tracks. */
export async function playOnDevice(deviceId: string, tracks: TrackSummary[], index = 0): Promise<void> {
  await api.sessions.command(deviceId, {
    command: { command: "play_queue", entries: tracks.map(entryFromTrack), index, position_ms: 0 },
  });
}

/** Move this device's playback to another device. */
export async function transferTo(deviceId: string): Promise<void> {
  const st = usePlayer.getState().snapshot();
  if (st.queue.length === 0) return;
  await api.sessions.command(deviceId, {
    command: { command: "play_queue", entries: st.queue, index: st.index, position_ms: st.position_ms },
  });
  usePlayer.getState().pause();
}


function handle(msg: ServerMessage) {
  switch (msg.type) {
    case "hello":
      useNet.getState().setWsConnected(true);
      void syncNow();
      break;
    case "changed":
      for (const e of msg.entities) pendingEntities.add(e);
      flushInvalidations();
      // A song downloaded (or added another way) may be one the queue streams.
      if (msg.entities.length === 0 || msg.entities.includes("track")) useMatches.getState().markStale();
      break;
    case "job": {
      const prev = useJobs.getState().jobs[msg.job.id];
      useJobs.getState().upsert(msg.job);
      void queryClient.invalidateQueries({ queryKey: ["jobs"] });
      const finished = msg.job.status === "done" || msg.job.status === "failed";
      if (finished && prev && prev.status !== msg.job.status && !msg.job.parent_id) {
        if (msg.job.status === "done") jobToast.success(msg.job.title, { description: "Finished" });
        else jobToast.error(msg.job.title, { description: msg.job.error ?? "Failed" });
        if (msg.job.kind.startsWith("sync.pins")) void refreshPins();
      }
      break;
    }
    case "session":
      useSessions.getState().upsert(msg.session);
      break;
    case "session_ended":
      useSessions.getState().ended(msg.device_id);
      break;
    case "command":
      void executeCommand(msg.command);
      break;
    case "notification":
      if (msg.level === "error") toast.error(msg.message);
      else if (msg.level === "warning" || msg.level === "warn") toast.warning(msg.message);
      else toast(msg.message);
      break;
    case "pong":
      break;
  }
}

function connect() {
  if (stopped || useAuth.getState().status !== "authed") return;
  try {
    socket = new WebSocket(wsUrl());
  } catch {
    schedule();
    return;
  }
  socket.onopen = () => {
    retry = 0;
    useNet.getState().setWsConnected(true);
    sendState();
    if (pingTimer) clearInterval(pingTimer);
    pingTimer = setInterval(() => send({ type: "ping" }), 25_000);
  };
  socket.onmessage = (ev) => {
    try {
      handle(JSON.parse(ev.data as string) as ServerMessage);
    } catch (e) {
      console.warn("bad ws message", e);
    }
  };
  socket.onclose = () => {
    useNet.getState().setWsConnected(false);
    if (pingTimer) clearInterval(pingTimer);
    socket = null;
    schedule();
  };
  socket.onerror = () => socket?.close();
}

function schedule() {
  if (stopped) return;
  if (retryTimer) clearTimeout(retryTimer);
  const delay = Math.min(30_000, 1000 * 2 ** retry) + Math.random() * 500;
  retry = Math.min(retry + 1, 6);
  retryTimer = setTimeout(connect, delay);
}

const sendState = throttle(() => {
  const s = usePlayer.getState();
  if (!Q.current(s.queue)) {
    send({ type: "idle" });
    return;
  }
  send({ type: "state", state: s.snapshot() });
}, 1000);

let lastSentPos = 0;
export function startWebsocket(): () => void {
  stopped = false;
  connect();
  const unsub = usePlayer.subscribe((s, prev) => {
    const changed =
      s.queue !== prev.queue ||
      s.playing !== prev.playing ||
      s.volume !== prev.volume ||
      s.seek !== prev.seek ||
      // Periodic position refresh while playing.
      (s.playing && Math.abs(s.positionMs - lastSentPos) > 10_000);
    if (changed) {
      lastSentPos = s.positionMs;
      sendState();
    }
  });
  const onOnline = () => {
    retry = 0;
    if (!socket) connect();
  };
  window.addEventListener("online", onOnline);
  return () => {
    stopped = true;
    unsub();
    window.removeEventListener("online", onOnline);
    if (retryTimer) clearTimeout(retryTimer);
    if (pingTimer) clearInterval(pingTimer);
    socket?.close();
    socket = null;
  };
}
