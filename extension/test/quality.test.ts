import { describe, expect, it } from "vitest";

import { assessQuality, qualitySummary } from "../src/quality";
import type { PageDocument } from "../src/types";

function page(overrides: Partial<PageDocument> = {}): PageDocument {
  return {
    adapter: "generic",
    trusted: false,
    title: "Example",
    url: "https://example.com/article",
    canonicalUrl: "https://example.com/article",
    sourceType: "web",
    text: "",
    quality: { root: "body", linkDensity: 0, paragraphs: 5 },
    warnings: [],
    ...overrides,
  };
}

const settings = { minChars: 500 };

describe("assessQuality", () => {
  it("accepts short output from a trusted adapter", () => {
    expect(assessQuality(settings, page({ trusted: true }), "hi")).toMatchObject({
      ok: true,
    });
  });

  it("rejects a password form", () => {
    const verdict = assessQuality(
      settings,
      page({
        quality: {
          root: "body",
          linkDensity: 0.1,
          paragraphs: 10,
          password: true,
        },
      }),
      "x".repeat(800),
    );
    expect(verdict.ok).toBe(false);
    expect(verdict.reason).toBe("login or password form");
  });

  it("rejects a page below the character threshold", () => {
    const verdict = assessQuality(settings, page(), "short");
    expect(verdict.ok).toBe(false);
    expect(verdict.reason).toContain("short page");
  });

  it("rejects a feed: mostly links with few paragraphs", () => {
    const verdict = assessQuality(
      settings,
      page({
        quality: { root: "body", linkDensity: 0.8, paragraphs: 3 },
      }),
      "x".repeat(2_000),
    );
    expect(verdict.ok).toBe(false);
    expect(verdict.reason).toContain("mostly links");
  });

  it("rejects an app shell with no article-like content", () => {
    const verdict = assessQuality(
      settings,
      page({ quality: { root: "body", linkDensity: 0.1, paragraphs: 1 } }),
      "x".repeat(1_000),
    );
    expect(verdict.ok).toBe(false);
    expect(verdict.reason).toBe("no article-like content");
  });

  it("accepts a long article rooted in main", () => {
    const verdict = assessQuality(
      settings,
      page({
        quality: { root: "main", linkDensity: 0.3, paragraphs: 20 },
      }),
      "x".repeat(3_000),
    );
    expect(verdict).toMatchObject({ ok: true, reason: "", chars: 3_000 });
  });

  it("lets minChars 0 disable the length check", () => {
    const verdict = assessQuality(
      { minChars: 0 },
      page({ quality: { root: "main", linkDensity: 0.1, paragraphs: 2 } }),
      "tiny",
    );
    expect(verdict.ok).toBe(true);
  });

  it("honours a custom link-density limit", () => {
    const verdict = assessQuality(
      { minChars: 0, maxLinkDensity: 0.4 },
      page({ quality: { root: "body", linkDensity: 0.5, paragraphs: 10 } }),
      "x".repeat(2_000),
    );
    expect(verdict.ok).toBe(false);
    expect(verdict.reason).toContain("mostly links");
  });

  it("honours a custom paragraph floor", () => {
    const verdict = assessQuality(
      { minChars: 0, minParagraphs: 4 },
      page({ quality: { root: "body", linkDensity: 0.1, paragraphs: 3 } }),
      "x".repeat(1_000),
    );
    expect(verdict.ok).toBe(false);
    expect(verdict.reason).toBe("no article-like content");
  });

  it("lets 100% link density and 0 paragraphs disable those checks", () => {
    const verdict = assessQuality(
      { minChars: 0, minParagraphs: 0, maxLinkDensity: 1 },
      page({ quality: { root: "body", linkDensity: 0.99, paragraphs: 0 } }),
      "tiny",
    );
    expect(verdict).toMatchObject({ ok: true, reason: "" });
  });
});

describe("qualitySummary", () => {
  it("sends only the compact numbers", () => {
    expect(
      qualitySummary(
        page({
          quality: { root: "article", linkDensity: 0.25, paragraphs: 4 },
        }),
        "12345",
      ),
    ).toEqual({
      root: "article",
      chars: 5,
      link_density: 0.25,
      paragraphs: 4,
    });
  });
});
