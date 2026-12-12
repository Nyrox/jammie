// AudioEngine: two <audio> elements so the next track is preloaded (near-gapless) and can be
// crossfaded. Optional Web Audio graph for loudness normalisation (per-track gain) and smooth fades.

export interface EngineCallbacks {
  onTime(ms: number): void;
  onDuration(ms: number): void;
  /** The active track ended (or a crossfade into the next track started). */
  onEnded(): void;
  onPlayingChange(playing: boolean): void;
  onBuffering(buffering: boolean): void;
  onError(message: string): void;
}

export interface LoadSpec {
  uid: string;
  src: string;
  gainDb: number | null;
  peak: number | null;
}

interface Slot {
  el: HTMLAudioElement;
  source: MediaElementAudioSourceNode | null;
  gain: GainNode | null;
  uid: string | null;
  spec: LoadSpec | null;
  ready: boolean;
}

const dbToLinear = (db: number) => Math.pow(10, db / 20);

export class AudioEngine {
  private slots: [Slot, Slot];
  private active = 0;
  private ctx: AudioContext | null = null;
  private master: GainNode | null = null;
  /** Unity-gain sum of both slots, pre master volume, for analysis only (never reaches the speakers). */
  private tap: GainNode | null = null;
  private volume = 0.8;
  private muted = false;
  private normalize = true;
  private crossfadeSec = 0;
  private crossfadeArmed = false;
  private fadeTimer: ReturnType<typeof setTimeout> | null = null;
  private pendingSeekMs: number | null = null;
  private wantPlay = false;

  constructor(private cb: EngineCallbacks) {
    this.slots = [this.makeSlot(), this.makeSlot()];
  }

  private makeSlot(): Slot {
    const el = new Audio();
    el.preload = "auto";
    // "anonymous" still sends cookies for same-origin requests; a redirect to S3 needs only CORS.
    el.crossOrigin = "anonymous";
    const slot: Slot = { el, source: null, gain: null, uid: null, spec: null, ready: false };
    const isActive = () => this.slots[this.active] === slot;
    el.addEventListener("timeupdate", () => {
      if (!isActive()) return;
      this.cb.onTime(el.currentTime * 1000);
      this.maybeStartCrossfade(slot);
    });
    el.addEventListener("durationchange", () => {
      if (isActive() && Number.isFinite(el.duration)) this.cb.onDuration(el.duration * 1000);
    });
    el.addEventListener("loadedmetadata", () => {
      slot.ready = true;
      if (isActive() && this.pendingSeekMs !== null) {
        el.currentTime = this.pendingSeekMs / 1000;
        this.pendingSeekMs = null;
      }
    });
    el.addEventListener("ended", () => {
      if (!isActive()) return;
      if (this.crossfadeArmed) return; // already advanced at crossfade start
      this.cb.onEnded();
    });
    el.addEventListener("playing", () => {
      if (!isActive()) return;
      this.cb.onBuffering(false);
      this.cb.onPlayingChange(true);
    });
    el.addEventListener("pause", () => {
      if (isActive() && !el.ended && !this.wantPlay) this.cb.onPlayingChange(false);
    });
    el.addEventListener("waiting", () => isActive() && this.cb.onBuffering(true));
    el.addEventListener("canplay", () => isActive() && this.cb.onBuffering(false));
    el.addEventListener("error", () => {
      if (!isActive() || !el.src) return;
      const code = el.error?.code;
      const msg =
        code === MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED
          ? "This source can't be played"
          : code === MediaError.MEDIA_ERR_NETWORK
            ? "Network error while streaming"
            : code === MediaError.MEDIA_ERR_DECODE
              ? "Could not decode audio"
              : "Playback failed";
      this.cb.onError(msg);
    });
    return slot;
  }

  /** Build the Web Audio graph lazily (must happen after a user gesture). */
  private ensureGraph(): void {
    if (this.ctx) {
      if (this.ctx.state === "suspended") void this.ctx.resume();
      return;
    }
    const Ctx = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!Ctx) return;
    try {
      const ctx = new Ctx();
      const master = ctx.createGain();
      master.connect(ctx.destination);
      const tap = ctx.createGain();
      for (const s of this.slots) {
        s.source = ctx.createMediaElementSource(s.el);
        s.gain = ctx.createGain();
        s.source.connect(s.gain).connect(master);
        s.gain.connect(tap);
        s.el.volume = 1;
      }
      this.ctx = ctx;
      this.master = master;
      this.tap = tap;
      this.applyVolume();
      for (const s of this.slots) this.applySlotGain(s, s === this.slots[this.active] ? 1 : 0);
    } catch (e) {
      console.warn("Web Audio unavailable, falling back to element volume", e);
      this.ctx = null;
    }
  }

  private normGain(spec: LoadSpec | null): number {
    if (!this.normalize || !spec || spec.gainDb === null) return 1;
    let g = dbToLinear(spec.gainDb);
    if (spec.peak && spec.peak > 0) g = Math.min(g, 1 / spec.peak); // prevent clipping
    return Math.max(0.05, Math.min(g, 4));
  }

  private applySlotGain(s: Slot, fade: number, rampSec = 0): void {
    const target = this.normGain(s.spec) * fade;
    if (s.gain && this.ctx) {
      const now = this.ctx.currentTime;
      s.gain.gain.cancelScheduledValues(now);
      if (rampSec > 0) {
        s.gain.gain.setValueAtTime(s.gain.gain.value, now);
        s.gain.gain.linearRampToValueAtTime(target, now + rampSec);
      } else {
        s.gain.gain.setValueAtTime(target, now);
      }
    } else {
      const vol = this.muted ? 0 : this.volume;
      s.el.volume = Math.max(0, Math.min(1, vol * Math.min(1, target)));
    }
  }

  private applyVolume(): void {
    const v = this.muted ? 0 : this.volume;
    if (this.master && this.ctx) {
      // Perceptual curve.
      this.master.gain.setTargetAtTime(v * v, this.ctx.currentTime, 0.02);
    } else {
      for (const s of this.slots) this.applySlotGain(s, s === this.slots[this.active] ? 1 : 0);
    }
  }

  private get cur(): Slot {
    return this.slots[this.active];
  }
  private get other(): Slot {
    return this.slots[1 - this.active];
  }

  currentUid(): string | null {
    return this.cur.uid;
  }

  /**
   * An audio node carrying what the engine plays (after normalisation and crossfades, before the
   * volume/mute stage), for visualisers. It is not connected to the output, so analysers attached
   * to it don't change what the user hears. Builds the Web Audio graph if needed, so call it from a
   * user gesture. Null when Web Audio is unavailable.
   */
  analysisTap(): { context: AudioContext; node: AudioNode } | null {
    this.ensureGraph();
    return this.ctx && this.tap ? { context: this.ctx, node: this.tap } : null;
  }

  /** Load `spec` as the current track. Uses the preloaded element when it matches. */
  load(spec: LoadSpec, autoplay: boolean, startMs = 0): void {
    this.wantPlay = autoplay;
    const fading = this.crossfadeArmed && this.crossfadeSec > 0 && !!this.ctx;
    this.crossfadeArmed = false;
    if (this.fadeTimer) {
      clearTimeout(this.fadeTimer);
      this.fadeTimer = null;
    }
    const prev = this.cur;
    if (this.other.uid === spec.uid && this.other.spec?.src === spec.src) {
      this.active = 1 - this.active;
    } else if (prev.uid !== spec.uid || prev.spec?.src !== spec.src) {
      // Load into the inactive slot so a fading-out track can keep playing.
      this.active = 1 - this.active;
      const s = this.cur;
      s.uid = spec.uid;
      s.spec = spec;
      s.ready = false;
      s.el.src = spec.src;
      s.el.load();
    }
    const next = this.cur;
    next.spec = spec;
    this.pendingSeekMs = startMs > 0 ? startMs : null;
    if (next.ready && startMs > 0) {
      next.el.currentTime = startMs / 1000;
      this.pendingSeekMs = null;
    } else if (next.ready && startMs === 0 && next.el.currentTime > 0 && next !== prev) {
      next.el.currentTime = 0;
    }
    if (next !== prev) {
      if (fading) {
        this.applySlotGain(next, 0);
        this.applySlotGain(next, 1, this.crossfadeSec);
        this.applySlotGain(prev, 0, this.crossfadeSec);
        const old = prev;
        this.fadeTimer = setTimeout(() => {
          old.el.pause();
          this.fadeTimer = null;
        }, this.crossfadeSec * 1000 + 100);
      } else {
        prev.el.pause();
        this.applySlotGain(prev, 0);
        this.applySlotGain(next, 1);
      }
    } else {
      this.applySlotGain(next, 1);
    }
    if (Number.isFinite(next.el.duration)) this.cb.onDuration(next.el.duration * 1000);
    if (autoplay) this.play();
    else next.el.pause();
  }

  /** Warm up the next track in the inactive element. */
  preload(spec: LoadSpec | null): void {
    const o = this.other;
    if (!spec) return;
    if (o.uid === spec.uid && o.spec?.src === spec.src) return;
    if (this.fadeTimer) return; // inactive element is still fading out
    o.el.pause();
    o.uid = spec.uid;
    o.spec = spec;
    o.ready = false;
    o.el.src = spec.src;
    o.el.preload = "auto";
    o.el.load();
    this.applySlotGain(o, 0);
  }

  private maybeStartCrossfade(slot: Slot): void {
    if (this.crossfadeSec <= 0 || this.crossfadeArmed || !this.ctx || !this.wantPlay) return;
    const d = slot.el.duration;
    if (!Number.isFinite(d) || d < this.crossfadeSec * 3) return;
    const remaining = d - slot.el.currentTime;
    if (remaining <= this.crossfadeSec && this.other.uid && this.other.ready) {
      this.crossfadeArmed = true;
      this.cb.onEnded();
    }
  }

  play(): void {
    this.wantPlay = true;
    this.ensureGraph();
    const el = this.cur.el;
    if (!el.src) return;
    const p = el.play();
    if (p) {
      p.catch((e: unknown) => {
        if (e instanceof DOMException && e.name === "NotAllowedError") {
          this.wantPlay = false;
          this.cb.onPlayingChange(false);
        } else if (e instanceof DOMException && e.name === "AbortError") {
          /* superseded by another load */
        } else {
          this.cb.onError(e instanceof Error ? e.message : "Playback failed");
        }
      });
    }
  }

  pause(): void {
    this.wantPlay = false;
    this.cur.el.pause();
  }

  stop(): void {
    this.pause();
    for (const s of this.slots) {
      s.el.removeAttribute("src");
      s.el.load();
      s.uid = null;
      s.spec = null;
      s.ready = false;
    }
  }

  seek(ms: number): void {
    const el = this.cur.el;
    if (this.cur.ready) el.currentTime = ms / 1000;
    else this.pendingSeekMs = ms;
    this.cb.onTime(ms);
  }

  restart(): void {
    this.seek(0);
    if (this.wantPlay) this.play();
  }

  setVolume(v: number, muted: boolean): void {
    this.volume = v;
    this.muted = muted;
    this.applyVolume();
  }

  setNormalize(on: boolean): void {
    this.normalize = on;
    this.applySlotGain(this.cur, 1);
  }

  setCrossfade(sec: number): void {
    this.crossfadeSec = sec;
  }

  positionMs(): number {
    return this.cur.el.currentTime * 1000;
  }
}
