import { canonicalize } from "mem2-ui/urlcanon.js";
import { describe, expect, it } from "vitest";

// The shared WASM module's own cases, mirroring urlcanon/src/lib.rs.
describe("canonicalize", () => {
  it("normalizes scheme/host case and root trailing slash", () => {
    expect(canonicalize("HTTPS://Example.COM/Docs/")).toBe("https://example.com/Docs/");
    expect(canonicalize("http://example.com")).toBe("http://example.com");
    expect(canonicalize("http://example.com/")).toBe("http://example.com");
  });

  it("trims whitespace and drops the fragment, keeping the query", () => {
    expect(canonicalize("  https://example.com/a/b?x=1#frag  ")).toBe(
      "https://example.com/a/b?x=1",
    );
  });

  it("gives bare hosts https", () => {
    expect(canonicalize("example.com/post/1")).toBe("https://example.com/post/1");
  });

  it("drops explicit default ports, keeps non-default ones", () => {
    expect(canonicalize("https://example.com:443/x")).toBe("https://example.com/x");
    expect(canonicalize("http://example.com:80/x")).toBe("http://example.com/x");
    expect(canonicalize("https://example.com:8443/x")).toBe("https://example.com:8443/x");
  });

  it("rejects non-http(s) and unparseable input", () => {
    expect(canonicalize("ftp://example.com/x")).toBeNull();
    expect(canonicalize("mailto:a@example.com")).toBeNull();
    expect(canonicalize("not a url")).toBeNull();
    expect(canonicalize("")).toBeNull();
    expect(canonicalize("   ")).toBeNull();
  });
});
