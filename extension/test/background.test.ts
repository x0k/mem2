import { describe, expect, it } from "vitest";

import {
  MAX_CAPTURE_BYTES,
  captureKeys,
  cleanText,
  fitUtf8,
  hostRulesFor,
  payloadFor,
  selectionDocument,
} from "../src/capturePayload";
import type { PageDocument } from "../src/types";

const BYTES = new TextEncoder();

function page(overrides: Partial<PageDocument> = {}): PageDocument {
  return {
    adapter: "generic",
    trusted: false,
    title: "An article",
    url: "https://example.com/article",
    sourceType: "web",
    text: "body",
    quality: { root: "article", linkDensity: 0.1, paragraphs: 4 },
    warnings: [],
    ...overrides,
  };
}

describe("cleanText", () => {
  it("normalizes CRLF and lone CR to newlines", () => {
    expect(cleanText("one\r\ntwo\rthree")).toBe("one\ntwo\nthree");
  });

  it("drops whitespace around line breaks and caps blank runs", () => {
    expect(cleanText("one  \n   two\n\n\n\nthree  ")).toBe("one\ntwo\n\nthree");
  });

  it("keeps inner spaces and tabs on a line", () => {
    expect(cleanText("a  b\tc")).toBe("a  b\tc");
  });

  it("trims the whole extraction", () => {
    expect(cleanText(" \n\t both ends \n ")).toBe("both ends");
  });

  it("keeps control characters and non-breaking spaces: only line layout is cleaned", () => {
    const nbsp = String.fromCharCode(0xa0);
    const nul = String.fromCharCode(0);
    const lineSeparator = String.fromCharCode(0x2028);
    // Only line layout is cleaned, never the characters a page carried.
    expect(cleanText(`a${nul}\u0001b${nbsp}\b`)).toBe(`a${nul}\u0001b${nbsp}\b`);
    expect(cleanText(`x${lineSeparator}\u0001y`)).toBe(`x${lineSeparator}\u0001y`);
    // Leading whitespace (including NBSP, which String.trim removes) goes;
    // the NUL is not whitespace and stays.
    expect(cleanText(` ${nbsp}${nul}x`)).toBe(`${nul}x`);
  });

  it("turns missing and non-string input into an empty body", () => {
    expect(cleanText(null)).toBe("");
    expect(cleanText(undefined)).toBe("");
    expect(cleanText("")).toBe("");
    expect(cleanText(0)).toBe("");
    expect(cleanText(42)).toBe("42");
    expect(cleanText({ toString: () => "stringified" })).toBe("stringified");
  });
});

describe("fitUtf8", () => {
  it("leaves text under the budget untouched", () => {
    expect(fitUtf8("hello", 10)).toEqual({ text: "hello", truncated: false });
  });

  it("returns text that is exactly at the limit untruncated", () => {
    expect(fitUtf8("abcd", 4)).toEqual({ text: "abcd", truncated: false });
    expect(fitUtf8("é", BYTES.encode("é").length)).toEqual({ text: "é", truncated: false });
  });

  it("cuts plain text at the byte limit", () => {
    const fitted = fitUtf8("abcdefghij", 5);
    expect(fitted.text).toBe("abcde");
    expect(fitted.truncated).toBe(true);
    expect(BYTES.encode(fitted.text).length).toBe(5);
  });

  it("never splits a multi-byte code point", () => {
    const fitted = fitUtf8("ééé", 4);
    expect(fitted.text).toBe("éé");
    expect(BYTES.encode(fitted.text).length).toBe(4);
    expect(fitted.truncated).toBe(true);
  });

  it("never leaves half of a surrogate pair", () => {
    const fitted = fitUtf8("😀😀", 4);
    // One whole emoji costs 4 UTF-8 bytes — the budget fits exactly one.
    expect(fitted.text).toBe("😀");
    expect(fitted.truncated).toBe(true);

    const midPair = fitUtf8("a😀b", 3);
    expect(midPair.text).toBe("a");
    expect(BYTES.encode(midPair.text).length).toBeLessThanOrEqual(3);
  });

  it("fits a budget smaller than the first code point", () => {
    expect(fitUtf8("éx", 1)).toEqual({ text: "", truncated: true });
  });

  it("respects the budget for a long mixed-script body", () => {
    const text = "abc😀".repeat(500);
    const fitted = fitUtf8(text, 1_000);
    expect(fitted.truncated).toBe(true);
    expect(BYTES.encode(fitted.text).length).toBeLessThanOrEqual(1_000);
    expect(text.startsWith(fitted.text)).toBe(true);
    // A code point boundary: no lone surrogate at the cut.
    expect(/[\uD800-\uDBFF]$/.test(fitted.text)).toBe(false);
  });
});

describe("captureKeys", () => {
  it("returns only the tab key when there is no page URL", () => {
    expect(captureKeys("https://example.com/a", undefined)).toEqual(["https://example.com/a"]);
    expect(captureKeys("https://example.com/a", "")).toEqual(["https://example.com/a"]);
  });

  it("collapses the tab key and the page key when they canonicalise alike", () => {
    expect(captureKeys("https://example.com/a", "https://example.com/a")).toEqual([
      "https://example.com/a",
    ]);
    // Host case folds away in the canonical form…
    expect(captureKeys("https://example.com/a", "https://EXAMPLE.com/a")).toEqual([
      "https://example.com/a",
    ]);
    // …but a trailing slash is a different canonical path, so both keys stay.
    expect(captureKeys("https://example.com/a", "https://example.com/a/")).toEqual([
      "https://example.com/a",
      "https://example.com/a/",
    ]);
  });

  it("keeps both forms when the adapter reports a different canonical URL", () => {
    expect(
      captureKeys("https://youtu.be/dQw4w9WgXcQ", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
    ).toEqual(["https://youtu.be/dQw4w9WgXcQ", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"]);
  });

  it("ignores an unparseable page URL", () => {
    expect(captureKeys("https://example.com/a", "not a url")).toEqual(["https://example.com/a"]);
  });
});

describe("payloadFor", () => {
  it("sends the URL, its canonical form as identity, and quality for a page", () => {
    const { payload, truncated } = payloadFor(page(), "page", "Body text");
    expect(payload).toEqual({
      body: "Body text",
      title: "An article",
      url: "https://example.com/article",
      external_id: "https://example.com/article",
      quality: { root: "article", chars: 9, link_density: 0.1, paragraphs: 4 },
      source_type: "web",
    });
    expect(truncated).toBe(false);
  });

  it("defaults the source type to web and omits an empty title", () => {
    const { payload } = payloadFor(page({ title: "", sourceType: "" }), "page", "Text");
    expect(payload.source_type).toBe("web");
    expect(payload).not.toHaveProperty("title");
  });

  it("omits URL and identity for a page the adapter could not place", () => {
    const { payload } = payloadFor(page({ url: "" }), "page", "Text");
    expect(payload).not.toHaveProperty("url");
    expect(payload).not.toHaveProperty("external_id");
  });

  it("keeps a non-canonical URL but still sends an identity when it canonicalises", () => {
    const { payload } = payloadFor(
      page({ url: "HTTPS://Example.COM/Post/?x=1#frag" }),
      "page",
      "Text",
    );
    expect(payload.url).toBe("HTTPS://Example.COM/Post/?x=1#frag");
    expect(payload.external_id).toBe("https://example.com/Post/?x=1");
  });

  it("content-addresses a selection: no URL, no identity, no quality", () => {
    const { payload } = payloadFor(page({ sourceType: "note" }), "selection", "Selected text");
    expect(payload).toEqual({
      // No url/external_id fields — the source URL rides along in the body.
      body: "Selected text\n\nSource: https://example.com/article",
      title: "An article — selection",
      source_type: "note",
    });
    expect(payload).not.toHaveProperty("url");
    expect(payload).not.toHaveProperty("external_id");
    expect(payload).not.toHaveProperty("quality");
  });

  it("moves a selection's source URL into the body where it is searchable", () => {
    const { payload } = payloadFor(
      page({ url: "https://example.com/article" }),
      "selection",
      "Selected text",
    );
    expect(payload.body).toBe("Selected text\n\nSource: https://example.com/article");
  });

  it("truncates a page body to the capture budget", () => {
    const { payload, truncated } = payloadFor(page(), "page", "x".repeat(MAX_CAPTURE_BYTES + 100));
    expect(truncated).toBe(true);
    expect(BYTES.encode(payload.body).length).toBe(MAX_CAPTURE_BYTES);
  });

  it("counts quality on the fitted text, not on the pre-truncation page", () => {
    const { payload } = payloadFor(page(), "page", "x".repeat(MAX_CAPTURE_BYTES + 100));
    expect(payload.quality?.chars).toBe(MAX_CAPTURE_BYTES);
  });

  it("reserves room for the selection suffix so the whole body stays within budget", () => {
    const url = "https://example.com/" + "long/".repeat(50);
    const { payload, truncated } = payloadFor(
      page({ url }),
      "selection",
      "y".repeat(MAX_CAPTURE_BYTES),
    );
    expect(truncated).toBe(true);
    expect(BYTES.encode(payload.body).length).toBeLessThanOrEqual(MAX_CAPTURE_BYTES);
    expect(payload.body.endsWith(`\n\nSource: ${url}`)).toBe(true);
  });

  it("caps a pathological URL instead of eating the body budget", () => {
    const url = `https://example.com/${"u".repeat(5_000)}`;
    const { payload } = payloadFor(page({ url }), "selection", "short body");
    const suffix = payload.body.slice(payload.body.indexOf("\n\nSource: "));
    expect(suffix).toBe(`\n\nSource: ${url.slice(0, 2_000)}`);
    expect(suffix.length).toBeLessThan(2_100);
  });

  it("keeps a short selection body intact despite a pathological URL", () => {
    const url = `https://example.com/${"u".repeat(5_000)}`;
    const body = "z".repeat(5_000);
    const { payload, truncated } = payloadFor(page({ url }), "selection", body);
    // The capped suffix reserve leaves the body budget effectively untouched.
    expect(truncated).toBe(false);
    expect(payload.body).toBe(`${body}\n\nSource: ${url.slice(0, 2_000)}`);
    expect(BYTES.encode(payload.body).length).toBeLessThanOrEqual(MAX_CAPTURE_BYTES);
  });
});

describe("selectionDocument", () => {
  it("marks a selection as a trusted note", () => {
    expect(
      selectionDocument({ title: "Heading", url: "https://example.com/a", text: "chosen words" }),
    ).toEqual({
      adapter: "selection",
      trusted: true,
      title: "Heading",
      url: "https://example.com/a",
      sourceType: "note",
      text: "chosen words",
      quality: { root: "selection", linkDensity: 0, paragraphs: 0 },
      warnings: [],
    });
  });

  it("fills missing fields with empty strings instead of undefined", () => {
    expect(selectionDocument({} as never)).toEqual({
      adapter: "selection",
      trusted: true,
      title: "",
      url: "",
      sourceType: "note",
      text: "",
      quality: { root: "selection", linkDensity: 0, paragraphs: 0 },
      warnings: [],
    });
  });
});

describe("hostRulesFor", () => {
  it("writes the host and its subdomains", () => {
    expect(hostRulesFor("example.com")).toEqual(["*://example.com/*", "*://*.example.com/*"]);
  });

  it("keeps a host that already carries subdomain labels", () => {
    expect(hostRulesFor("docs.example.com")).toEqual([
      "*://docs.example.com/*",
      "*://*.docs.example.com/*",
    ]);
  });
});
