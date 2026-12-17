// Karaoke-style lyrics: synced lines follow playback (the sung line large and bright, word by
// word when the source has word timings), click a line to jump there. Japanese lines show their
// romanization underneath.
import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Languages } from "lucide-react";
import { api } from "@/api/endpoints";
import type { LyricLine, QueueEntry, TrackSummary } from "@/api/types";
import { cn } from "@/lib/utils";
import { usePlayer } from "@/stores/player";
import { useUi } from "@/stores/ui";
import { IconButton } from "@/components/ui/Button";
import { Empty, Loading } from "@/components/ui/Misc";

/** Lines are shown a little early, like a singer's cue. */
const LEAD_MS = 250;

export function useLyrics(entry: QueueEntry | null | undefined, track: TrackSummary | undefined) {
  const q = entry?.track_id
    ? { track_id: entry.track_id }
    : entry?.remote
      ? { title: entry.remote.title, artist: entry.remote.artist, album: entry.remote.album ?? undefined, duration_ms: entry.remote.duration_ms ?? undefined }
      : null;
  return useQuery({
    queryKey: ["lyrics", entry?.track_id ?? (entry?.remote ? `${entry.remote.provider}:${entry.remote.id}` : ""), track?.title],
    queryFn: () => api.lyrics.get(q!),
    enabled: !!q,
    staleTime: Infinity,
  });
}

export function LyricsView({ entry, track }: { entry: QueueEntry | null | undefined; track: TrackSummary | undefined }) {
  const q = useLyrics(entry, track);
  const romaji = useUi((s) => s.lyricsRomaji);
  const lines = q.data?.lines ?? [];
  const hasRomaji = lines.some((l) => l.romaji);
  if (q.isPending) return <Loading />;
  if (!q.data || lines.length === 0) return <Empty title={q.data?.instrumental ? "Instrumental" : "No lyrics found"} />;
  return (
    <div className="relative">
      <div className="sticky top-0 z-10 flex justify-end">
        {hasRomaji && (
          <IconButton label={romaji ? "Hide romaji" : "Show romaji"} active={romaji} onClick={() => useUi.getState().setLyricsRomaji(!romaji)}>
            <Languages className="size-4" />
          </IconButton>
        )}
      </div>
      {q.data.synced ? <SyncedLyrics lines={lines} romaji={romaji} /> : <PlainLyrics lines={lines} romaji={romaji} />}
      <p className="mt-8 text-xs text-faint">Lyrics: {q.data.source}</p>
    </div>
  );
}

function PlainLyrics({ lines, romaji }: { lines: LyricLine[]; romaji: boolean }) {
  return (
    <div className="space-y-1 text-xl font-bold text-white/85">
      {lines.map((l, i) =>
        l.text ? (
          <div key={i}>
            <p dir="auto">{l.text}</p>
            {romaji && l.romaji && <p className="text-base font-medium text-white/55">{l.romaji}</p>}
          </div>
        ) : (
          <div key={i} className="h-4" />
        ),
      )}
    </div>
  );
}

function SyncedLyrics({ lines, romaji }: { lines: LyricLine[]; romaji: boolean }) {
  const pos = usePlayer((s) => s.positionMs);
  const current = useMemo(() => {
    let idx = -1;
    for (let i = 0; i < lines.length; i++) {
      if ((lines[i].time_ms ?? 0) <= pos + LEAD_MS) idx = i;
      else break;
    }
    return idx;
  }, [lines, pos]);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  // Follow the song, unless the listener just scrolled to read ahead.
  const [userScroll, setUserScroll] = useState(0);
  useEffect(() => {
    if (Date.now() - userScroll < 4000) return;
    // Scroll the lyrics box only: scrollIntoView also scrolls the (fixed) now-playing view
    // around it, shifting the whole screen up and leaving a bar at the bottom.
    const el = refs.current[current];
    let box = el?.parentElement ?? null;
    while (box && !/(auto|scroll)/.test(getComputedStyle(box).overflowY)) box = box.parentElement;
    if (!el || !box) return;
    const top = el.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop - box.clientHeight / 2 + el.offsetHeight / 2;
    box.scrollTo({ top, behavior: "smooth" });
  }, [current, userScroll]);
  return (
    <div className="space-y-4 py-[30vh] text-2xl leading-tight font-extrabold sm:text-3xl" onWheel={() => setUserScroll(Date.now())} onTouchMove={() => setUserScroll(Date.now())}>
      {lines.map((l, i) => {
        const state = i === current ? "now" : i < current ? "past" : "next";
        return (
          <button
            key={i}
            ref={(el) => {
              refs.current[i] = el;
            }}
            type="button"
            onClick={() => {
              if (l.time_ms !== null) usePlayer.getState().seekTo(l.time_ms);
              setUserScroll(0);
            }}
            className={cn(
              "block w-full text-left transition-all duration-300 hover:text-white",
              state === "now" ? "text-white" : state === "past" ? "text-white/35" : "text-white/55",
              !l.text && "h-6",
            )}
          >
            <span dir="auto" className="block">
              {state === "now" && l.words.length > 0 ? <Words line={l} pos={pos} /> : l.text || (state === "now" ? "♪" : "")}
            </span>
            {romaji && l.romaji && <span className={cn("mt-1 block text-lg font-semibold", state === "now" ? "text-white/80" : "opacity-70")}>{l.romaji}</span>}
          </button>
        );
      })}
    </div>
  );
}

/** Word-synced line: sung words lit, the rest dim. */
function Words({ line, pos }: { line: LyricLine; pos: number }) {
  return (
    <>
      {line.words.map((w, i) => (
        <span key={i} className={cn("transition-colors duration-150", w.time_ms <= pos + LEAD_MS ? "text-white" : "text-white/45")}>
          {w.text}
        </span>
      ))}
    </>
  );
}
