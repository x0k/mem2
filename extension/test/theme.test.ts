import { beforeEach, describe, expect, it, vi } from "vitest";

const store: Record<string, unknown> = {};
const listeners = new Set<(changes: Record<string, unknown>, area: string) => void>();

function stubBrowser(): void {
  vi.stubGlobal("browser", {
    storage: {
      local: {
        get: async (key: string) => ({ [key]: store[key] }),
        set: async (values: Record<string, unknown>) => {
          Object.assign(store, values);
          for (const listener of listeners) {
            listener(
              Object.fromEntries(
                Object.entries(values).map(([key, value]) => [key, { newValue: value }]),
              ),
              "local",
            );
          }
        },
      },
      onChanged: {
        addListener: (listener: (changes: Record<string, unknown>, area: string) => void) =>
          listeners.add(listener),
        removeListener: (listener: (changes: Record<string, unknown>, area: string) => void) =>
          listeners.delete(listener),
      },
    },
  });
}

stubBrowser();
const { THEME_KEY, extensionThemeAdapter } = await import("../src/theme");

beforeEach(() => {
  for (const key of Object.keys(store)) delete store[key];
  listeners.clear();
  stubBrowser();
});

describe("extensionThemeAdapter", () => {
  it("defaults to system when nothing is stored", async () => {
    await expect(extensionThemeAdapter.load()).resolves.toBe("system");
  });

  it("loads a stored preference verbatim, system included", async () => {
    store[THEME_KEY] = "light";
    await expect(extensionThemeAdapter.load()).resolves.toBe("light");
    store[THEME_KEY] = "system";
    await expect(extensionThemeAdapter.load()).resolves.toBe("system");
  });

  it("rejects junk values as system", async () => {
    store[THEME_KEY] = "auto";
    await expect(extensionThemeAdapter.load()).resolves.toBe("system");
    store[THEME_KEY] = 42;
    await expect(extensionThemeAdapter.load()).resolves.toBe("system");
  });

  it("saves under its own key without touching settings", async () => {
    await extensionThemeAdapter.save("dark");
    expect(store).toEqual({ [THEME_KEY]: "dark" });
  });

  it("reports changes from other contexts and unsubscribes cleanly", async () => {
    const seen: string[] = [];
    const unsubscribe = extensionThemeAdapter.subscribe?.((preference) => seen.push(preference));
    await extensionThemeAdapter.save("light");
    expect(seen).toEqual(["light"]);
    unsubscribe?.();
    await extensionThemeAdapter.save("dark");
    expect(seen).toEqual(["light"]);
    expect(listeners.size).toBe(0);
  });
});
