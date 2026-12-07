import { describe, expect, it } from "vitest";

import { decisionUrl, _resultOf } from "../src/decision";

describe("decisionUrl", () => {
  it("strips the query string and fragment", () => {
    expect(decisionUrl({ url: "https://example.com/article?q=secret#section" })).toBe(
      "https://example.com/article",
    );
  });

  it("prefers the canonical URL", () => {
    expect(
      decisionUrl({
        url: "https://example.com/a?x=1",
        canonicalUrl: "https://example.com/b?y=2",
      }),
    ).toBe("https://example.com/b");
  });

  it("rejects non-http URLs and empty input", () => {
    expect(decisionUrl({ url: "chrome://extensions" })).toBe("");
    expect(decisionUrl({ url: "not a url" })).toBe("");
    expect(decisionUrl(null)).toBe("");
  });
});

describe("resultOf", () => {
  it("accepts the three labels and defaults to unsure", () => {
    expect(_resultOf({ decision: "keep" })).toEqual({
      decision: "keep",
      degraded: false,
    });
    expect(_resultOf({ decision: "skip", degraded: true })).toEqual({
      decision: "skip",
      degraded: true,
    });
    expect(_resultOf({ decision: "maybe" })).toEqual({
      decision: "unsure",
      degraded: false,
    });
    expect(_resultOf(null)).toEqual({ decision: "unsure", degraded: false });
  });
});
