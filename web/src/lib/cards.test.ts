import { describe, expect, it } from "vitest";

import { hitCard } from "./cards";
import type { Hit } from "./types";

function hit(overrides: Partial<Hit> = {}): Hit {
  return {
    document_id: "doc-1",
    seq: 1,
    title: "A title",
    url: null,
    external_id: null,
    domain: null,
    source_type: "note",
    captured_at: "2026-01-01T00:00:00Z",
    score: 1,
    matched: "both",
    snippet: "An excerpt",
    summary: "A summary",
    categories: [],
    distance: null,
    chunk_ordinal: null,
    ...overrides,
  };
}

describe("hitCard", () => {
  it("strips a trailing semantic excerpt marker", () => {
    expect(hitCard(hit({ snippet: "An excerpt …" })).snippet).toBe("An excerpt");
  });

  it("strips a trailing FTS excerpt marker", () => {
    expect(hitCard(hit({ snippet: "An excerpt … " })).snippet).toBe("An excerpt");
  });

  it("keeps a leading excerpt marker", () => {
    expect(hitCard(hit({ snippet: "… An excerpt" })).snippet).toBe("… An excerpt");
  });

  it("falls back to the summary when the snippet is only the marker", () => {
    expect(hitCard(hit({ snippet: " …", summary: "A summary" })).snippet).toBe("A summary");
  });

  it("collapses paragraph breaks and whitespace runs in a snippet", () => {
    expect(
      hitCard(hit({ snippet: "First paragraph.\n\nSecond   paragraph  with\tspaces." })).snippet,
    ).toBe("First paragraph. Second paragraph with spaces.");
  });

  it("leaves an ordinary snippet unchanged", () => {
    expect(hitCard(hit({ snippet: "An ordinary excerpt." })).snippet).toBe("An ordinary excerpt.");
  });
});
