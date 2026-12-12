import { describe, expect, it } from "vitest";
import { albumQuery } from "./Albums";

describe("albumQuery", () => {
  it("leaves singles out by default", () => {
    expect(albumQuery("", false)).toBe("-type:single");
    expect(albumQuery("  radiohead ", false)).toBe("radiohead -type:single");
  });

  it("shows everything when singles are switched on", () => {
    expect(albumQuery("", true)).toBeUndefined();
    expect(albumQuery("radiohead", true)).toBe("radiohead");
  });

  it("lets an explicit type filter win", () => {
    expect(albumQuery("type:single", false)).toBe("type:single");
    expect(albumQuery("year:1990..1999 -type:ep", false)).toBe("year:1990..1999 -type:ep");
    expect(albumQuery("Type:EP", false)).toBe("Type:EP");
  });

  it("does not mistake a word ending in 'type' for a filter", () => {
    expect(albumQuery("prototype:", false)).toBe("prototype: -type:single");
  });
});
