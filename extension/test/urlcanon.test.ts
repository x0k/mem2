import { canonicalize } from "mem2-ui/urlcanon.js";
import { describe, expect, it } from "vitest";

// These cases mirror `urlcanon/src/lib.rs`; keeping both suites in step is what
// makes the WebAssembly module a shared implementation rather than a copy.
describe("canonicalize", () => {
  it("normalizes the scheme, host and a bare root path", () => {
    expect(canonicalize("HTTPS://Example.COM/Docs/")).toBe("https://example.com/Docs/");
    expect(canonicalize("http://example.com")).toBe("http://example.com");
    expect(canonicalize("http://example.com/")).toBe("http://example.com");
    expect(canonicalize("  https://example.com/a/b?x=1#frag  ")).toBe(
      "https://example.com/a/b?x=1",
    );
  });

  it("accepts a bare host as https", () => {
    expect(canonicalize("example.com/post/1")).toBe("https://example.com/post/1");
  });

  it("drops default ports but keeps a non-default one", () => {
    expect(canonicalize("https://example.com:443/x")).toBe("https://example.com/x");
    expect(canonicalize("http://example.com:80/x")).toBe("http://example.com/x");
    expect(canonicalize("http://example.com:8080/x")).toBe("http://example.com:8080/x");
  });

  it("rejects anything that is not a web URL", () => {
    expect(canonicalize("file:///etc/passwd")).toBeNull();
    expect(canonicalize("javascript:alert(1)")).toBeNull();
    expect(canonicalize("mailto:x@example.com")).toBeNull();
    expect(canonicalize("")).toBeNull();
    expect(canonicalize("   ")).toBeNull();
    expect(canonicalize("not a url at all")).toBeNull();
  });

  it("is idempotent", () => {
    const once = canonicalize("HTTPS://Example.COM/a/b?x=1#frag");
    expect(once).toBe("https://example.com/a/b?x=1");
    expect(canonicalize(once)).toBe(once);
  });
});
