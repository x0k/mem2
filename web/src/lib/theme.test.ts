// Subpath import: the package root re-exports every .svelte component,
// which Vitest (no Svelte plugin) cannot parse.
import { isThemePreference, resolveTheme } from "mem2-ui/theme.js";
import { describe, expect, it } from "vitest";

describe("isThemePreference", () => {
  it("accepts the three preferences", () => {
    expect(isThemePreference("system")).toBe(true);
    expect(isThemePreference("light")).toBe(true);
    expect(isThemePreference("dark")).toBe(true);
  });

  it("rejects stored junk and missing values", () => {
    expect(isThemePreference("auto")).toBe(false);
    expect(isThemePreference("")).toBe(false);
    expect(isThemePreference(null)).toBe(false);
    expect(isThemePreference(undefined)).toBe(false);
    expect(isThemePreference(0)).toBe(false);
  });
});

describe("resolveTheme", () => {
  it("defers to the system theme under system", () => {
    expect(resolveTheme("system", "dark")).toBe("dark");
    expect(resolveTheme("system", "light")).toBe("light");
  });

  it("explicit choices win over the system theme", () => {
    expect(resolveTheme("light", "dark")).toBe("light");
    expect(resolveTheme("dark", "light")).toBe("dark");
  });
});
