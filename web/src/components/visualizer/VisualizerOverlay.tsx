// Fullscreen MilkDrop visualizer (Butterchurn) reacting to the engine's audio. Lazily loaded.
import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Dices, Info, Maximize, Minimize, Pause, Play, Timer, TimerOff, X } from "lucide-react";
import { playingInYouTubeEmbed, visualizerTap } from "@/audio/bridge";
import { cn } from "@/lib/utils";
import { entryInfo, usePlayer } from "@/stores/player";
import * as Q from "@/stores/queue";
import { CYCLE_CHOICES, useVisualizer } from "@/stores/visualizer";
import { IconButton, Spinner } from "@/components/ui/Button";
import { getBroken, putBroken } from "@/visualizer/cache";
import { stopConverter } from "@/visualizer/converter";
import { LICENSE_URL, loadPresetIndex } from "@/visualizer/loader";
import { PresetDeck, type PresetMeta } from "@/visualizer/presets";
import { VisualizerRuntime } from "@/visualizer/runtime";

const BLEND_SEC = 2.7;
const IDLE_MS = 2500;

type Phase = { kind: "loading" } | { kind: "ready" } | { kind: "error"; message: string };

export default function VisualizerOverlay() {
  const rootRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const runtimeRef = useRef<VisualizerRuntime | null>(null);
  const deckRef = useRef<PresetDeck | null>(null);
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const [preset, setPreset] = useState<PresetMeta | null>(null);
  const [shownCount, setShownCount] = useState(0);
  const [categories, setCategories] = useState<{ name: string; count: number }[]>([]);
  const [skipped, setSkipped] = useState(0);
  const [idle, setIdle] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [inEmbed, setInEmbed] = useState(false);
  const [sourceUrl, setSourceUrl] = useState<string | null>(null);

  const autoCycle = useVisualizer((s) => s.autoCycle);
  const cycleSec = useVisualizer((s) => s.cycleSec);
  const category = useVisualizer((s) => s.category);
  const close = useCallback(() => useVisualizer.getState().setOpen(false), []);

  // ---- Visualizer lifecycle --------------------------------------------------------------------
  useEffect(() => {
    const canvas = canvasRef.current!;
    let runtime: VisualizerRuntime | null = null;
    let cancelled = false;
    let shown = false;

    const pickRandom = () => deckRef.current?.random() ?? null;
    (async () => {
      const tap = visualizerTap();
      if (!tap) throw new Error("This browser can't analyse audio (Web Audio is unavailable).");
      const index = await loadPresetIndex().catch((e: unknown) => {
        throw new Error(`Couldn't load the visualizer presets (${e instanceof Error ? e.message : String(e)}).`);
      });
      if (cancelled) return;
      if (index.presets.length === 0) throw new Error("The server's preset list is empty.");
      const deck = new PresetDeck(index.presets);
      // Presets that didn't work before (with this converter) are skipped.
      for (const path of await getBroken()) deck.markBroken(path);
      if (cancelled) return;
      setSourceUrl(index.sourceUrl);
      const st = useVisualizer.getState();
      deck.setCategory(st.category);
      if (deck.category !== st.category) st.setCategory(deck.category); // category no longer exists
      deckRef.current = deck;
      setCategories(deck.categories());

      runtime = new VisualizerRuntime(
        canvas,
        tap,
        {
          onPreset: (meta) => {
            if (cancelled) return;
            shown = true;
            setPreset(meta);
            setShownCount((n) => n + 1);
            setPhase({ kind: "ready" });
            useVisualizer.getState().setPresetId(meta.id);
          },
          onBroken: (meta, e, permanent) => {
            console.warn(`Visualizer: skipping preset "${meta.id}"`, e);
            deck.markBroken(meta.id);
            if (permanent) void putBroken(meta.id, e instanceof Error ? e.message : String(e));
            if (!cancelled) setSkipped((n) => n + 1);
          },
          onExhausted: () => {
            if (!cancelled && !shown) setPhase({ kind: "error", message: "None of the presets could be loaded." });
          },
        },
        () => {
          const cur = deck.current;
          if (cur) {
            deck.markBroken(cur.id);
            void putBroken(cur.id, "failed while rendering");
          }
          void runtime?.load(pickRandom(), pickRandom, 0);
        },
      );
      runtimeRef.current = runtime;
      const rect = canvas.getBoundingClientRect();
      runtime.resize(rect.width, rect.height, window.devicePixelRatio || 1);
      runtime.start();
      const first = (st.presetId && deck.select(st.presetId)) || deck.random();
      await runtime.load(first, pickRandom, 0);
    })().catch((e: unknown) => {
      if (cancelled) return;
      const message =
        e instanceof Error && /webgl/i.test(e.message)
          ? "Your browser or graphics driver doesn't support WebGL 2, which the visualizer needs."
          : e instanceof Error
            ? e.message
            : "The visualizer failed to start.";
      setPhase({ kind: "error", message });
      runtime?.dispose();
    });

    return () => {
      cancelled = true;
      runtime?.dispose();
      stopConverter();
      runtimeRef.current = null;
      deckRef.current = null;
    };
  }, []);

  // Keep the drawing buffer matched to the element size.
  useEffect(() => {
    const canvas = canvasRef.current!;
    const ro = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      runtimeRef.current?.resize(width, height, window.devicePixelRatio || 1);
    });
    ro.observe(canvas);
    return () => ro.disconnect();
  }, []);

  // ---- Navigation ------------------------------------------------------------------------------
  const go = useCallback((how: "next" | "prev" | "random") => {
    const deck = deckRef.current;
    const runtime = runtimeRef.current;
    if (!deck || !runtime) return;
    const pick = how === "random" ? () => deck.random() : () => deck.step(how === "next" ? 1 : -1);
    void runtime.load(pick(), pick, BLEND_SEC);
  }, []);

  // Auto-cycle: a random preset every `cycleSec`, counted from the last change.
  useEffect(() => {
    if (!autoCycle || phase.kind !== "ready") return;
    const t = setTimeout(() => go("random"), cycleSec * 1000);
    return () => clearTimeout(t);
  }, [autoCycle, cycleSec, phase.kind, shownCount, go]);

  // Category filter.
  useEffect(() => {
    const deck = deckRef.current;
    if (!deck || deck.category === category) return;
    deck.setCategory(category);
    if (!deck.current) go("random");
  }, [category, categories, go]);

  // ---- Audio availability: the YouTube embed's audio is out of reach -------------------------
  useEffect(() => {
    const check = () => setInEmbed(playingInYouTubeEmbed());
    check();
    const t = setInterval(check, 1000);
    return () => clearInterval(t);
  }, []);

  // ---- Fullscreen ------------------------------------------------------------------------------
  const toggleFullscreen = useCallback(() => {
    const root = rootRef.current;
    if (!root) return;
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
    else void root.requestFullscreen?.().catch(() => undefined);
  }, []);
  useEffect(() => {
    const onChange = () => setFullscreen(document.fullscreenElement === rootRef.current);
    document.addEventListener("fullscreenchange", onChange);
    return () => {
      document.removeEventListener("fullscreenchange", onChange);
      if (document.fullscreenElement === rootRef.current) void document.exitFullscreen().catch(() => undefined);
    };
  }, []);

  // ---- Controls auto-hide ----------------------------------------------------------------------
  const idleTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const wake = useCallback(() => {
    setIdle(false);
    if (idleTimer.current) clearTimeout(idleTimer.current);
    idleTimer.current = setTimeout(() => {
      // Keep the controls up while the pointer is on them or the keyboard focus is in them.
      const root = rootRef.current;
      if (root?.querySelector("[data-controls]:hover, [data-controls] :focus-visible")) return wake();
      setIdle(true);
    }, IDLE_MS);
  }, []);
  useEffect(() => {
    wake();
    return () => {
      if (idleTimer.current) clearTimeout(idleTimer.current);
    };
  }, [wake]);

  // ---- Keyboard --------------------------------------------------------------------------------
  useEffect(() => {
    const restore = document.activeElement as HTMLElement | null;
    // Focus the overlay itself (not a button, so Space keeps toggling playback).
    rootRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "SELECT" || tag === "INPUT" || tag === "TEXTAREA") {
        if (e.key === "Escape") (e.target as HTMLElement).blur();
        return;
      }
      const handled = () => {
        e.preventDefault();
        e.stopPropagation();
        wake();
      };
      switch (e.key) {
        case "Escape":
          handled();
          close();
          break;
        case "ArrowRight":
          handled();
          go("next");
          break;
        case "ArrowLeft":
          handled();
          go("prev");
          break;
        case "r":
        case "R":
          handled();
          go("random");
          break;
        case "c":
        case "C": {
          handled();
          const s = useVisualizer.getState();
          s.setAutoCycle(!s.autoCycle);
          break;
        }
        case "f":
        case "F":
          handled();
          toggleFullscreen();
          break;
      }
    };
    // Capture phase: these keys mean something else in the app's global shortcuts.
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      restore?.focus?.();
    };
  }, [close, go, toggleFullscreen, wake]);

  const deck = deckRef.current;
  const showControls = !idle || phase.kind !== "ready";

  return (
    <div
      ref={rootRef}
      role="dialog"
      aria-modal="true"
      aria-label="Visualizer"
      tabIndex={-1}
      className={cn("fixed inset-0 z-[60] overflow-hidden bg-black text-white outline-none select-none [color-scheme:dark]", !showControls && "cursor-none")}
      onPointerMove={wake}
      onPointerDown={wake}
    >
      <canvas ref={canvasRef} className="absolute inset-0 size-full" onDoubleClick={toggleFullscreen} />

      {phase.kind === "loading" && (
        <div className="absolute inset-0 flex items-center justify-center text-white/70" role="status">
          <Spinner className="size-7" />
          <span className="sr-only">Loading visualizer…</span>
        </div>
      )}
      {phase.kind === "error" && (
        <div className="absolute inset-0 flex items-center justify-center p-6">
          <p className="max-w-md text-center text-sm text-white/80">{phase.message}</p>
        </div>
      )}

      {/* Top bar: preset info, options, close */}
      <div
        data-controls
        className={cn(
          "absolute inset-x-0 top-0 flex items-start gap-3 bg-gradient-to-b from-black/70 to-transparent px-4 pt-[max(env(safe-area-inset-top),12px)] pb-10 transition-opacity duration-300",
          showControls ? "opacity-100" : "pointer-events-none opacity-0",
        )}
      >
        <div className="min-w-0 flex-1 pt-1.5">
          {preset ? (
            <>
              <div className="truncate text-sm font-semibold" title={preset.name}>
                {preset.name}
              </div>
              <div className="truncate text-xs text-white/60">
                {[preset.category, preset.group].filter(Boolean).join(" · ")}
                {deck && <span className="ml-2 tabular-nums">{deck.size} presets</span>}
                {skipped > 0 && <span className="ml-2">· {skipped} skipped (failed to load)</span>}
              </div>
            </>
          ) : (
            <div className="text-sm text-white/60">MilkDrop visualizer</div>
          )}
        </div>
        {categories.length > 1 && (
          <select
            aria-label="Preset category"
            value={category ?? ""}
            onChange={(e) => useVisualizer.getState().setCategory(e.target.value || null)}
            className="h-9 max-w-40 cursor-pointer rounded-lg border border-white/15 bg-black/50 px-2 text-sm text-white outline-none hover:bg-black/70 focus:border-white/40"
          >
            <option value="">All categories</option>
            {categories.map((c) => (
              <option key={c.name} value={c.name}>
                {c.name} ({c.count})
              </option>
            ))}
          </select>
        )}
        <div className="flex items-center gap-1">
          <IconButton
            label={autoCycle ? `Auto-cycle on (every ${cycleSec}s) — C` : "Auto-cycle off — C"}
            active={autoCycle}
            onClick={() => useVisualizer.getState().setAutoCycle(!autoCycle)}
          >
            {autoCycle ? <Timer className="size-5" /> : <TimerOff className="size-5" />}
          </IconButton>
          {autoCycle && (
            <select
              aria-label="Auto-cycle interval"
              value={cycleSec}
              onChange={(e) => useVisualizer.getState().setCycleSec(Number(e.target.value))}
              className="h-9 cursor-pointer rounded-lg border border-white/15 bg-black/50 px-2 text-sm text-white outline-none hover:bg-black/70 focus:border-white/40"
            >
              {CYCLE_CHOICES.map((s) => (
                <option key={s} value={s}>
                  {s}s
                </option>
              ))}
            </select>
          )}
          {document.fullscreenEnabled && (
            <IconButton label={fullscreen ? "Exit full screen — F" : "Full screen — F"} onClick={toggleFullscreen}>
              {fullscreen ? <Minimize className="size-5" /> : <Maximize className="size-5" />}
            </IconButton>
          )}
          <IconButton label="Close visualizer — Esc" onClick={close}>
            <X className="size-6" />
          </IconButton>
        </div>
      </div>

      {/* Bottom bar: now playing, preset navigation */}
      <div
        data-controls
        className={cn(
          "absolute inset-x-0 bottom-0 flex flex-col items-center gap-3 bg-gradient-to-t from-black/70 to-transparent px-4 pt-12 pb-[max(env(safe-area-inset-bottom),16px)] transition-opacity duration-300",
          showControls ? "opacity-100" : "pointer-events-none opacity-0",
        )}
      >
        {inEmbed && (
          <div className="flex max-w-lg items-start gap-2 rounded-xl bg-black/60 px-3 py-2 text-xs text-white/80 backdrop-blur">
            <Info className="mt-px size-4 shrink-0 text-white/60" />
            <span>
              This track plays in YouTube's embedded player, whose audio the browser keeps from Jammie, so the visuals
              won't follow the music. Turn off "Instant YouTube playback" in Settings to stream YouTube through Jammie.
            </span>
          </div>
        )}
        <div className="flex w-full max-w-3xl items-center gap-3">
          <NowPlayingMini />
          <div className="flex items-center gap-1 rounded-full bg-black/50 p-1 backdrop-blur">
            <IconButton label="Previous preset — ←" onClick={() => go("prev")} disabled={phase.kind !== "ready"}>
              <ChevronLeft className="size-5" />
            </IconButton>
            <IconButton label="Random preset — R" onClick={() => go("random")} disabled={phase.kind !== "ready"}>
              <Dices className="size-5" />
            </IconButton>
            <IconButton label="Next preset — →" onClick={() => go("next")} disabled={phase.kind !== "ready"}>
              <ChevronRight className="size-5" />
            </IconButton>
          </div>
        </div>
        <p className="text-[11px] text-white/45">
          Presets from projectM&apos;s{" "}
          <a href={sourceUrl ?? "https://github.com/projectM-visualizer/presets-cream-of-the-crop"} target="_blank" rel="noreferrer" className="underline-offset-2 hover:text-white/80 hover:underline">
            Cream of the Crop
          </a>{" "}
          pack, by their authors (named in each preset) ·{" "}
          <a href={LICENSE_URL} target="_blank" rel="noreferrer" className="underline-offset-2 hover:text-white/80 hover:underline">
            license note
          </a>
        </p>
      </div>
    </div>
  );
}

function NowPlayingMini() {
  const entry = usePlayer((s) => Q.current(s.queue));
  const tracks = usePlayer((s) => s.tracks);
  const playing = usePlayer((s) => s.playing);
  const info = entryInfo(entry, tracks);
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2">
      {info && (
        <>
          <IconButton label={playing ? "Pause" : "Play"} onClick={() => usePlayer.getState().toggle()}>
            {playing ? <Pause className="size-5 fill-current" /> : <Play className="size-5 fill-current" />}
          </IconButton>
          <div className="min-w-0 text-left">
            <div dir="auto" className="truncate text-sm font-semibold">
              {info.title}
            </div>
            <div dir="auto" className="truncate text-xs text-white/60">
              {info.artist}
            </div>
          </div>
        </>
      )}
    </div>
  );
}
