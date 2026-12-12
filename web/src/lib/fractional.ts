// Fractional indexing: order keys that always leave room between two neighbours.
// Keys are base-62 fractions (digits 0-9A-Za-z, byte-order sortable), never ending in "0".

export const DIGITS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE = DIGITS.length;

function digit(c: string | undefined): number {
  if (c === undefined) return 0;
  const i = DIGITS.indexOf(c);
  if (i < 0) throw new Error(`invalid fractional index digit ${JSON.stringify(c)}`);
  return i;
}

/** A key strictly between `a` ("" = start) and `b` (null = end). Requires a < b. */
function midpoint(a: string, b: string | null): string {
  if (b !== null) {
    let n = 0;
    while ((a[n] ?? "0") === b[n]) n++;
    if (n > 0) return b.slice(0, n) + midpoint(a.slice(n), b.slice(n));
  }
  const da = a ? digit(a[0]) : 0;
  const db = b !== null ? digit(b[0]) : BASE;
  if (db - da > 1) {
    return DIGITS[Math.round((da + db) / 2)];
  }
  if (b !== null && b.length > 1) {
    return b.slice(0, 1);
  }
  return DIGITS[da] + midpoint(a.slice(1), null);
}

export function isValidKey(k: string): boolean {
  return k.length > 0 && !k.endsWith("0") && [...k].every((c) => DIGITS.includes(c));
}

/** Key between `a` and `b`; either may be null (open end). */
export function keyBetween(a: string | null, b: string | null): string {
  if (a !== null && b !== null && a >= b) throw new Error(`keyBetween: ${a} >= ${b}`);
  return midpoint(a ?? "", b);
}

/** `n` ascending keys between `a` and `b`, spread evenly (balanced recursion). */
export function keysBetween(a: string | null, b: string | null, n: number): string[] {
  if (n <= 0) return [];
  if (n === 1) return [keyBetween(a, b)];
  const mid = Math.floor(n / 2);
  const m = keyBetween(a, b);
  return [...keysBetween(a, m, mid), m, ...keysBetween(m, b, n - mid - 1)];
}

/** Byte-order comparison (the server orders positions the same way). */
export function compareKeys(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}
