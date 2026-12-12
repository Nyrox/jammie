import type { SortOrder } from "@/api/types";

/** Sorts that read best biggest/newest first: dates, counts, ratings, completeness. */
const DESC_FIRST = new Set(["added", "last_played", "played", "plays", "rating", "complete", "album_count", "track_count", "duration"]);

/** The direction a sort starts in when picked; the order button still flips it. */
export function naturalOrder(sort: string): SortOrder {
  return DESC_FIRST.has(sort) ? "desc" : "asc";
}
