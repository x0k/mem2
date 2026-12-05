import { describe, expect, it } from "vitest";
import { compilePattern } from "../src/settings";
import { parseRegistry, parseStoredRegistry, policyFor } from "../src/policy";
import type { CompiledRegistry, Registry } from "../src/types";

function compiled(registry: Registry): CompiledRegistry {
  return {
    ...registry,
    tests: registry.patterns
      .map(compilePattern)
      .filter((test): test is NonNullable<typeof test> => Boolean(test)),
  };
}

describe("parseRegistry", () => {
  it("flattens categories and keeps full URLPattern strings", () => {
    const registry = parseRegistry(
      {
        Webmail: [
          "*://mail.example.com/*",
          { hostname: "*.mail.example.com" },
        ],
        Docs: ["https://example.org/docs/*"],
      },
      "English sites",
    );
    expect(registry.name).toBe("English sites");
    expect(registry.patterns).toHaveLength(3);
    expect(registry.patterns).toContain("*://mail.example.com/*");
    expect(registry.patterns).toContainEqual({ hostname: "*.mail.example.com" });
  });

  it("drops duplicate entries and comment lines", () => {
    const registry = parseRegistry(
      {
        Sites: ["*://example.com/*", "  *://example.com/*  ", "# a comment", ""],
      },
      "en",
    );
    expect(registry.patterns).toEqual(["*://example.com/*"]);
  });

  it("rejects a registry without patterns or with bad values", () => {
    expect(() => parseRegistry({ Sites: [] }, "en")).toThrow(/no patterns/);
    expect(() =>
      parseRegistry({ Sites: ["*://example.com/* extra"] }, "en"),
    ).toThrow(/spaces/);
    expect(() =>
      parseRegistry({ Sites: [{ hostname: "example.com", typo: "x" }] }, "en"),
    ).toThrow(/Unknown URLPattern field/);
    expect(() => parseRegistry({ Sites: "not an array" }, "en")).toThrow(
      /must be an array/,
    );
  });
});

describe("policyFor", () => {
  it("marks a matching host for manual capture only", () => {
    const registry = parseRegistry(
      { Webmail: [{ hostname: "mail.example.com" }] },
      "webmail",
    );
    const compiledRegistry = compiled({
      ...registry,
      id: "r1",
      addedAt: 0,
    });

    expect(
      policyFor("https://mail.example.com/inbox", [compiledRegistry]),
    ).toEqual({ action: "manual", registry: "webmail" });
    expect(
      policyFor("https://example.com/article", [compiledRegistry]),
    ).toEqual({ action: "auto", registry: "" });
  });

  it("keeps apex and subdomains separate, as URLPattern does", () => {
    const registry = parseRegistry(
      { Sites: [{ hostname: "example.com" }] },
      "sites",
    );
    const compiledRegistry = compiled({ ...registry, id: "r1", addedAt: 0 });

    expect(policyFor("https://example.com/x", [compiledRegistry]).action).toBe(
      "manual",
    );
    expect(policyFor("https://www.example.com/x", [compiledRegistry]).action).toBe(
      "auto",
    );
  });
});

describe("parseStoredRegistry", () => {
  it("validates the stored shape", () => {
    expect(
      parseStoredRegistry({
        name: "en",
        patterns: ["*://example.com/*"],
      }),
    ).toEqual({ name: "en", patterns: ["*://example.com/*"] });
    expect(() => parseStoredRegistry({ patterns: [] })).toThrow(/needs a name/);
  });
});
