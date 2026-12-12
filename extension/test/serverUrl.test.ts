import { describe, expect, it } from "vitest";

import {
  isLoopbackHost,
  normalizeHostname,
  parseServerOrigin,
  siteHostFor,
} from "../src/serverUrl";
import { parseUrl } from "../src/settings";

describe("parseUrl (re-exported from settings)", () => {
  it("accepts http/https and rejects other schemes and junk", () => {
    expect(parseUrl("https://example.com/x")?.hostname).toBe("example.com");
    expect(parseUrl("ftp://example.com/x")).toBeNull();
    expect(parseUrl("not a url")).toBeNull();
    expect(parseUrl(null)).toBeNull();
  });
});

describe("parseServerOrigin", () => {
  it("returns the origin, trimming trailing slashes", () => {
    expect(parseServerOrigin("http://127.0.0.1:8799")).toEqual({
      origin: "http://127.0.0.1:8799",
    });
    expect(parseServerOrigin("https://example.com///")).toEqual({
      origin: "https://example.com",
    });
  });

  it("classifies each problem", () => {
    expect(parseServerOrigin("")).toEqual({ problem: "empty" });
    expect(parseServerOrigin("  ")).toEqual({ problem: "empty" });
    expect(parseServerOrigin("ftp://example.com")).toEqual({ problem: "scheme" });
    expect(parseServerOrigin("https://user:pass@example.com")).toEqual({ problem: "base-only" });
    expect(parseServerOrigin("https://example.com/?x=1")).toEqual({ problem: "base-only" });
    expect(parseServerOrigin("https://example.com/api")).toEqual({ problem: "origin-only" });
    const invalid = parseServerOrigin("not a url");
    expect(invalid).toMatchObject({ problem: "invalid" });
    expect("cause" in invalid && invalid.cause).toBeInstanceOf(Error);
  });
});

describe("normalizeHostname / isLoopbackHost", () => {
  it("lowercases and strips IPv6 brackets", () => {
    expect(normalizeHostname("EXAMPLE.com")).toBe("example.com");
    expect(normalizeHostname("[::1]")).toBe("::1");
  });

  it("recognises only the exact loopback forms", () => {
    expect(isLoopbackHost("localhost")).toBe(true);
    expect(isLoopbackHost("LOCALHOST")).toBe(true);
    expect(isLoopbackHost("127.0.0.1")).toBe(true);
    expect(isLoopbackHost("[::1]")).toBe(true);
    expect(isLoopbackHost("::1")).toBe(true);
    expect(isLoopbackHost("foo.localhost")).toBe(false);
    expect(isLoopbackHost("192.168.1.5")).toBe(false);
    expect(isLoopbackHost("example.com")).toBe(false);
  });
});

describe("siteHostFor", () => {
  it("strips www. and lowercases, empty for junk", () => {
    expect(siteHostFor("https://www.Example.COM/page")).toBe("example.com");
    expect(siteHostFor("https://sub.example.com/")).toBe("sub.example.com");
    expect(siteHostFor("not a url")).toBe("");
    expect(siteHostFor("ftp://example.com/")).toBe("");
  });
});
