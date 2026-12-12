// Helpers for the search/filter query language (see docs/ARCHITECTURE.md → Search).
import type { QueryFilter } from "@/api/types";

export const FILTER_FIELDS: { field: string; example: string; help: string }[] = [
  { field: "artist", example: 'artist:"my bloody"', help: "Artist name contains" },
  { field: "album", example: "album:loveless", help: "Album title contains" },
  { field: "title", example: "title:soon", help: "Track title contains" },
  { field: "genre", example: "genre:shoegaze", help: "Has genre (includes sub-genres)" },
  { field: "tag", example: "tag:summer", help: "Has your tag" },
  { field: "year", example: "year:1988..1995", help: "Release year or range" },
  { field: "rating", example: "rating:>=8", help: "Your rating 0–10" },
  { field: "plays", example: "plays:>10", help: "Play count" },
  { field: "added", example: "added:<30d", help: "Added within (d/w/m/y)" },
  { field: "played", example: "played:>1y", help: "Last played (older than / within)" },
  { field: "loved", example: "loved:true", help: "Loved" },
  { field: "is", example: "is:lossless", help: "lossless | hires | remote | unrated | bonus" },
  { field: "source", example: "source:youtube", help: "Has a source from provider" },
  { field: "type", example: "type:ep", help: "album | ep | single | compilation | live | track | artist" },
  { field: "sort", example: "sort:plays", help: "plays | added | rating | year | random" },
];

/** Split a query into tokens, keeping quoted phrases (and `field:"quoted value"`) together. */
export function tokenize(q: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quoted = false;
  for (const ch of q) {
    if (ch === '"') {
      quoted = !quoted;
      cur += ch;
    } else if (/\s/.test(ch) && !quoted) {
      if (cur) out.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  if (cur) out.push(cur);
  return out;
}

/** Quote a value if it contains whitespace, quotes or a colon. */
export function quoteValue(v: string): string {
  if (/[\s":]/.test(v) || v === "") return `"${v.replace(/"/g, "")}"`;
  return v;
}

export function filterToken(field: string, value: string, negated = false): string {
  return `${negated ? "-" : ""}${field}:${quoteValue(value)}`;
}

function tokenField(tok: string): string | null {
  const m = /^-?([a-z_]+):/i.exec(tok);
  return m ? m[1].toLowerCase() : null;
}

/** Remove every `field:` token (negated or not). */
export function removeFilter(q: string, field: string): string {
  return tokenize(q)
    .filter((t) => tokenField(t) !== field.toLowerCase())
    .join(" ");
}

/** Replace any `field:` tokens with a single `field:value`. */
export function setFilter(q: string, field: string, value: string, negated = false): string {
  const rest = removeFilter(q, field);
  return [rest, filterToken(field, value, negated)].filter(Boolean).join(" ");
}

/** Add a filter token without removing existing ones (e.g. two genres). */
export function addFilter(q: string, field: string, value: string, negated = false): string {
  const tok = filterToken(field, value, negated);
  const toks = tokenize(q);
  if (toks.includes(tok)) return q;
  return [...toks, tok].join(" ");
}

/** Remove one specific token matching a parsed filter. */
export function removeParsedFilter(q: string, f: QueryFilter): string {
  return tokenize(q)
    .filter((t) => {
      if (tokenField(t) !== f.field.toLowerCase()) return true;
      const neg = t.startsWith("-");
      const raw = t.slice(t.indexOf(":") + 1).replace(/^"|"$/g, "");
      return !(neg === f.negated && raw.toLowerCase().includes(f.value.toLowerCase()));
    })
    .join(" ");
}

export function describeFilter(f: QueryFilter): string {
  const op = f.op === "=" || f.op === "contains" ? ":" : f.op === "range" ? " " : ` ${f.op} `;
  return `${f.negated ? "not " : ""}${f.field}${op}${f.value}`;
}

/** The free-text part of a query (no field tokens). */
export function freeText(q: string): string {
  return tokenize(q)
    .filter((t) => tokenField(t) === null)
    .join(" ");
}
