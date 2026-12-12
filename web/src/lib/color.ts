export function parseHex(hex: string | null | undefined): [number, number, number] | null {
  if (!hex) return null;
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return null;
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function luminance([r, g, b]: [number, number, number]): number {
  const f = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}

/** Brighten very dark colours so they work as an accent on a dark UI. */
export function accentFrom(hex: string | null | undefined, fallback = "#a78bfa"): string {
  const rgb = parseHex(hex);
  if (!rgb) return fallback;
  let [r, g, b] = rgb;
  for (let i = 0; i < 12 && luminance([r, g, b]) < 0.18; i++) {
    r = Math.min(255, Math.round(r * 1.15 + 18));
    g = Math.min(255, Math.round(g * 1.15 + 18));
    b = Math.min(255, Math.round(b * 1.15 + 18));
  }
  return `#${((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1)}`;
}

export function foregroundOn(hex: string): string {
  const rgb = parseHex(hex);
  if (!rgb) return "#0b0b10";
  return luminance(rgb) > 0.4 ? "#0b0b10" : "#ffffff";
}

export function withAlpha(hex: string | null | undefined, alpha: number, fallback = "#a78bfa"): string {
  const rgb = parseHex(hex) ?? parseHex(fallback)!;
  return `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${alpha})`;
}

/** Apply the global accent colour (CSS variables used by Tailwind's `accent` colour). */
export function applyAccent(hex: string | null | undefined): void {
  const accent = accentFrom(hex);
  const root = document.documentElement.style;
  root.setProperty("--jm-accent", accent);
  root.setProperty("--jm-accent-fg", foregroundOn(accent));
}

/** Deterministic colour from a string (placeholder covers). */
export function hashColor(s: string): string {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) >>> 0;
  return `hsl(${h % 360} 45% 38%)`;
}
