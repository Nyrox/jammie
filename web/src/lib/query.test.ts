import { describe, expect, it } from "vitest";
import { toQueryString } from "@/api/client";
import { addFilter, freeText, quoteValue, removeFilter, removeParsedFilter, setFilter, tokenize } from "./query";

describe("query string", () => {
  it("drops empty values and encodes unicode", () => {
    expect(toQueryString({ a: 1, b: null, c: undefined, d: "", e: "Björk & Кино" })).toBe(
      "?a=1&e=Bj%C3%B6rk+%26+%D0%9A%D0%B8%D0%BD%D0%BE",
    );
    expect(toQueryString({})).toBe("");
    expect(toQueryString({ list: ["opus", "aac"] })).toBe("?list=opus%2Caac");
  });
});

describe("query language", () => {
  it("tokenizes quoted values", () => {
    expect(tokenize('artist:"my bloody valentine" loveless  year:1991')).toEqual([
      'artist:"my bloody valentine"',
      "loveless",
      "year:1991",
    ]);
  });

  it("quotes values when needed", () => {
    expect(quoteValue("shoegaze")).toBe("shoegaze");
    expect(quoteValue("dream pop")).toBe('"dream pop"');
  });

  it("sets, adds and removes filters", () => {
    let q = "soon genre:shoegaze";
    q = setFilter(q, "genre", "dream pop");
    expect(q).toBe('soon genre:"dream pop"');
    q = addFilter(q, "genre", "shoegaze", true);
    expect(q).toBe('soon genre:"dream pop" -genre:shoegaze');
    expect(removeFilter(q, "genre")).toBe("soon");
    expect(freeText(q)).toBe("soon");
    expect(
      removeParsedFilter(q, { field: "genre", op: "=", value: "shoegaze", negated: true }),
    ).toBe('soon genre:"dream pop"');
  });
});
