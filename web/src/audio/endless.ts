// Endless mode: whenever the queue runs low, append a radio batch built from the queue's
// context (or its latest tracks), never repeating a song that was already queued.
import { toast } from "sonner";
import { api } from "@/api/endpoints";
import { errorMessage } from "@/api/client";
import type { RadioRequest, Seed } from "@/api/types";
import { BATCH, LOW_WATER, contextSeeds, emptyKnown, freshTracks, knownFrom, recentSeeds, recentSongs, seedsId, type Known } from "@/lib/endless";
import { radioEntries } from "@/lib/playback";
import { isOffline } from "@/stores/net";
import { usePlayer, keepsGoing } from "@/stores/player";
import * as Q from "@/stores/queue";
import { useRadio } from "@/stores/radio";

/** Library ids sent as exclusions, newest kept. */
const MAX_EXCLUDE = 2000;

let started = false;
let inflight = false;
/** Queue shape of the last attempt; a failed or empty top-up is retried only once it changes. */
let lastAttempt = "";
/** First entry of the queue the history belongs to; a new queue starts a new history. */
let session = "";
/** Everything endless added in this session, even if since removed from the queue. */
let history: Known = emptyKnown();
/** Session that was last told it can't be extended (said once, not on every track change). */
let notified = "";

function notifyOnce(msg: string) {
  if (notified === session) return;
  notified = session;
  toast(msg);
}

function sessionOf(q: Q.QueueState): string {
  return q.items[0]?.uid ?? "";
}

function attemptKey(q: Q.QueueState): string {
  return `${sessionOf(q)}:${q.items.length}:${q.items.at(-1)?.uid ?? ""}:${q.index}`;
}

function wanted(q: Q.QueueState): boolean {
  return keepsGoing(q) && q.index >= 0 && Q.remaining(q) < LOW_WATER;
}

async function check(): Promise<void> {
  const q = usePlayer.getState().queue;
  if (inflight || !wanted(q) || isOffline()) return;
  const key = attemptKey(q);
  if (key === lastAttempt) return;
  lastAttempt = key;
  inflight = true;
  try {
    await topUp();
  } catch (e) {
    toast.error(`Endless mode: ${errorMessage(e)}`);
  } finally {
    inflight = false;
  }
  // The queue may have moved on (or been topped up only partly) while the request ran.
  void check();
}

async function topUp(): Promise<void> {
  const s0 = usePlayer.getState();
  if (sessionOf(s0.queue) !== session) {
    session = sessionOf(s0.queue);
    history = emptyKnown();
  }
  const requests: (Partial<RadioRequest> & { seeds: Seed[] })[] = [];
  // Songs like the last ones played, from the library and online (like Spotify's autoplay).
  const similar_to = recentSongs(s0.queue.items, s0.tracks);
  // Settings → Playback: endless may add music you don't have (default) or only the library's.
  const online = s0.endlessOnline ? {} : { discovery: 0 };
  const fromContext = contextSeeds(s0.context);
  if (fromContext.length) {
    // Keep the preset/weights of the radio or mix that is playing, when we still know them.
    const r = useRadio.getState();
    const same = s0.context?.kind === "radio" && r.request && seedsId(r.seeds) === s0.context.id;
    requests.push({ discovery: 0.3, ...(same ? r.request : {}), ...online, seeds: fromContext, similar_to });
  }
  const recent = recentSeeds(s0.queue.items);
  if (recent.length) requests.push({ seeds: recent, similar_to, discovery: 0.3, ...online });
  else if (similar_to.length) requests.push({ seeds: [], similar_to, ...online });
  if (requests.length === 0) {
    notifyOnce("Endless mode needs a song in the queue to build a radio from");
    return;
  }

  for (const extra of requests) {
    const known = knownFrom(usePlayer.getState().queue.items, usePlayer.getState().tracks, history);
    const exclude = [...known.ids].slice(-MAX_EXCLUDE);
    // A mix's fixed random seed would keep proposing the same (excluded) picks; let the server vary them.
    const { random_seed: _fixed, ...rest } = extra;
    const res = await api.radio.generate({ ...rest, size: BATCH, exclude_track_ids: exclude });
    const s = usePlayer.getState();
    // Turned off, or a different queue started, while the radio was being built.
    if (!keepsGoing(s.queue) || sessionOf(s.queue) !== session) return;
    const now = knownFrom(s.queue.items, s.tracks, history);
    const fresh = freshTracks(res.tracks, now);
    const { entries, lib } = radioEntries(fresh);
    if (entries.length === 0) continue;
    history = now;
    useRadio.getState().addReasons(fresh);
    s.rememberTracks(lib);
    s.enqueueEntries(entries, "end");
    resumeIfWaiting();
    return;
  }
  notifyOnce("Endless mode ran out of new tracks to add");
}

/** Playback ran off the end before the top-up arrived: carry on with the first new entry. */
function resumeIfWaiting() {
  const s = usePlayer.getState();
  if (!s.endlessWait) return;
  const cur = Q.current(s.queue);
  if (s.endlessWait !== cur?.uid || s.playing) {
    usePlayer.setState({ endlessWait: null });
    return;
  }
  const r = Q.advance(s.queue);
  usePlayer.setState(
    r.ended ? { endlessWait: null } : { queue: r.state, playing: true, positionMs: 0, error: null, endlessWait: null },
  );
}

export function initEndless(): void {
  if (started) return;
  started = true;
  usePlayer.subscribe((s, prev) => {
    if (s.queue !== prev.queue || s.context !== prev.context) void check();
  });
  void check();
}
