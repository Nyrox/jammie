// Drives a Butterchurn (WebGL MilkDrop) visualizer: render loop, sizing, and preset loading that
// skips presets which fail to fetch, compile (equations → WebAssembly) or link (GLSL shaders).
// Only imported by the lazily loaded visualizer overlay, so Butterchurn stays out of the main bundle.
import butterchurn, { type ButterchurnVisualizer } from "butterchurn";
import { PresetUnusableError } from "./common";
import { loadPreset } from "./loader";
import type { PresetMeta } from "./presets";

/** Cap on rendered pixels (the canvas is scaled up beyond this); keeps big/HiDPI screens smooth. */
const MAX_PIXELS = 1920 * 1080;
const MAX_ATTEMPTS = 8;

export interface RuntimeEvents {
  onPreset(meta: PresetMeta): void;
  /** `meta` couldn't be shown; `permanent` when the preset itself is at fault (not the network). */
  onBroken(meta: PresetMeta, error: unknown, permanent: boolean): void;
  /** No usable preset could be loaded for a request. */
  onExhausted(): void;
}

export class VisualizerRuntime {
  private viz: ButterchurnVisualizer;
  private frame = 0;
  private disposed = false;
  private seq = 0;
  private chain: Promise<void> = Promise.resolve();
  private renderErrors = 0;
  /** Set while the loaded preset is unusable (until the next one loads): keep the last frame. */
  private hold = false;

  /** Throws if WebGL 2 isn't available. */
  constructor(
    private canvas: HTMLCanvasElement,
    private audio: { context: AudioContext; node: AudioNode },
    private events: RuntimeEvents,
    private recover: () => void,
  ) {
    // Butterchurn assumes WebGL 2 and fails obscurely without it, so check first.
    const probe = typeof WebGL2RenderingContext === "undefined" ? null : document.createElement("canvas").getContext("webgl2");
    if (!probe) throw new Error("WebGL 2 is not available");
    probe.getExtension("WEBGL_lose_context")?.loseContext();
    this.viz = butterchurn.createVisualizer(audio.context, canvas, {
      width: canvas.width || 800,
      height: canvas.height || 600,
      pixelRatio: 1,
      textureRatio: 1,
      onlyUseWASM: true,
    });
    if (!this.viz.gl) throw new Error("WebGL 2 is not available");
    this.viz.connectAudio(audio.node);
  }

  /** Size the drawing buffer for a canvas of `cssWidth`×`cssHeight` CSS pixels. */
  resize(cssWidth: number, cssHeight: number, dpr: number): void {
    if (this.disposed || cssWidth <= 0 || cssHeight <= 0) return;
    let w = cssWidth * dpr;
    let h = cssHeight * dpr;
    const scale = Math.min(1, Math.sqrt(MAX_PIXELS / (w * h)));
    w = Math.max(1, Math.round(w * scale));
    h = Math.max(1, Math.round(h * scale));
    if (w === this.canvas.width && h === this.canvas.height) return;
    this.canvas.width = w;
    this.canvas.height = h;
    this.viz.setRendererSize(w, h);
  }

  start(): void {
    if (this.frame || this.disposed) return;
    const tick = () => {
      this.frame = requestAnimationFrame(tick);
      if (this.hold) return;
      try {
        this.viz.render();
        this.renderErrors = 0;
      } catch (e) {
        // A preset that throws while rendering (e.g. a WebAssembly trap): move on, but don't spin.
        if (++this.renderErrors === 3) {
          console.warn("Visualizer preset failed while rendering", e);
          this.recover();
        }
      }
    };
    this.frame = requestAnimationFrame(tick);
  }

  stop(): void {
    if (this.frame) cancelAnimationFrame(this.frame);
    this.frame = 0;
  }

  /**
   * Show `first`, falling back to `retry()` picks when a preset can't be used. Requests are
   * serialised and only the latest pending one runs, so rapid clicks don't pile up loads.
   */
  load(first: PresetMeta | null, retry: () => PresetMeta | null, blendSec: number): Promise<void> {
    const my = ++this.seq;
    this.chain = this.chain.then(async () => {
      let meta = first;
      let blend = blendSec;
      for (let attempt = 0; meta && attempt < MAX_ATTEMPTS; attempt++) {
        if (my !== this.seq || this.disposed) return;
        try {
          const preset = await loadPreset(meta);
          if (my !== this.seq || this.disposed) return;
          try {
            await this.viz.loadPreset(preset, blend);
          } catch (e) {
            throw new PresetUnusableError(`equations: ${e instanceof Error ? e.message : String(e)}`);
          }
          if (this.disposed) return;
          if (!this.shadersLinked()) {
            this.hold = true;
            throw new PresetUnusableError("shader failed to compile in WebGL");
          }
          this.hold = false;
          this.renderErrors = 0;
          this.events.onPreset(meta);
          return;
        } catch (e) {
          if (this.disposed) return;
          this.events.onBroken(meta, e, e instanceof PresetUnusableError);
          blend = 0;
          meta = retry();
        }
      }
      if (my === this.seq && !this.disposed) this.events.onExhausted();
    });
    return this.chain;
  }

  /** Whether the current preset's warp and composite shader programs linked. */
  private shadersLinked(): boolean {
    const gl = this.viz.gl;
    const r = this.viz.renderer;
    if (!gl || !r) return true;
    for (const program of [r.warpShader?.shaderProgram, r.compShader?.shaderProgram]) {
      if (program && !gl.getProgramParameter(program, gl.LINK_STATUS)) return false;
    }
    return true;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.stop();
    try {
      this.viz.disconnectAudio(this.audio.node);
    } catch {
      /* already disconnected */
    }
    try {
      // Frees the GPU resources now rather than whenever the context is garbage collected.
      this.viz.loseGLContext();
    } catch {
      /* extension unavailable */
    }
  }
}
