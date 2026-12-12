import type { ArtistRef, CreditInput } from "@/api/types";

/**
 * Rebuild editable credit parts from a display credit and its linked artists.
 * Join phrases are recovered from the text between artist names; when a name
 * can't be found in the credit, a plain " & " is used.
 */
export function creditsFrom(credit: string, artists: ArtistRef[]): CreditInput[] {
  if (artists.length === 0) return credit ? [{ name: credit, join_phrase: "" }] : [];
  const spans: { start: number; end: number }[] = [];
  let pos = 0;
  let ok = true;
  for (const a of artists) {
    const i = credit.indexOf(a.name, pos);
    if (i < 0) {
      ok = false;
      break;
    }
    spans.push({ start: i, end: i + a.name.length });
    pos = i + a.name.length;
  }
  return artists.map((a, i) => {
    let join = "";
    if (ok) join = i + 1 < spans.length ? credit.slice(spans[i].end, spans[i + 1].start) : credit.slice(spans[i].end);
    else join = i + 1 < artists.length ? " & " : "";
    return { ...(a.id ? { artist_id: a.id } : {}), name: a.name, join_phrase: join };
  });
}

export function creditText(parts: CreditInput[]): string {
  return parts.map((p) => p.name + p.join_phrase).join("");
}

export function sameCredits(a: CreditInput[], b: CreditInput[]): boolean {
  return (
    a.length === b.length &&
    a.every((x, i) => x.name === b[i].name && x.join_phrase === b[i].join_phrase && (x.artist_id ?? null) === (b[i].artist_id ?? null))
  );
}
