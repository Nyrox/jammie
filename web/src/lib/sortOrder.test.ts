import { describe, expect, it } from "vitest";
import { naturalOrder } from "./sortOrder";
import { useUi } from "@/stores/ui";

describe("list sorting", () => {
  it("starts dates, counts and ratings newest/biggest first", () => {
    expect(["added", "last_played", "played", "rating", "complete"].map(naturalOrder)).toEqual(["desc", "desc", "desc", "desc", "desc"]);
    expect(["title", "artist", "name", "year", "random"].map(naturalOrder)).toEqual(["asc", "asc", "asc", "asc", "asc"]);
  });

  it("remembers the last sort per list", () => {
    useUi.getState().setListSort("albums", "added", "desc");
    useUi.getState().setListSort("songs", "title", "asc");
    expect(useUi.getState().listSorts).toMatchObject({ albums: { sort: "added", order: "desc" }, songs: { sort: "title", order: "asc" } });
  });
});
