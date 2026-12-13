import { afterEach, describe, expect, it, vi } from "vitest";

import { THEME_STORAGE_KEY, themeAdapter } from "./theme";

type StorageHandler = (event: StorageEvent) => void;

interface FakeWindow {
  localStorage: {
    getItem: ReturnType<typeof vi.fn<(key: string) => string | null>>;
    setItem: ReturnType<typeof vi.fn<(key: string, value: string) => void>>;
  };
  addEventListener: ReturnType<typeof vi.fn<(type: string, handler: StorageHandler) => void>>;
  removeEventListener: ReturnType<typeof vi.fn<(type: string, handler: StorageHandler) => void>>;
  listeners: Set<StorageHandler>;
  store: Map<string, string>;
}

function fakeWindow(initial: Record<string, string> = {}): FakeWindow {
  const store = new Map(Object.entries(initial));
  const listeners = new Set<StorageHandler>();
  const fake: FakeWindow = {
    store,
    listeners,
    localStorage: {
      getItem: vi.fn((key: string) => store.get(key) ?? null),
      setItem: vi.fn((key: string, value: string) => {
        store.set(key, value);
      }),
    },
    addEventListener: vi.fn((type: string, handler: StorageHandler) => {
      if (type === "storage") listeners.add(handler);
    }),
    removeEventListener: vi.fn((type: string, handler: StorageHandler) => {
      if (type === "storage") listeners.delete(handler);
    }),
  };
  vi.stubGlobal("window", fake);
  return fake;
}

function dispatchStorage(fake: FakeWindow, key: string | null, newValue: string | null): void {
  const event = { key, newValue } as StorageEvent;
  for (const handler of [...fake.listeners]) handler(event);
}

describe("themeAdapter.load", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("returns the stored valid preference", () => {
    fakeWindow({ [THEME_STORAGE_KEY]: "light" });
    expect(themeAdapter.load()).toBe("light");
  });

  it('returns "system" when nothing is stored', () => {
    fakeWindow();
    expect(themeAdapter.load()).toBe("system");
  });

  it('returns "system" for an invalid stored value', () => {
    fakeWindow({ [THEME_STORAGE_KEY]: "sepia" });
    expect(themeAdapter.load()).toBe("system");
  });

  it('returns "system" when storage throws', () => {
    const fake = fakeWindow({ [THEME_STORAGE_KEY]: "dark" });
    fake.localStorage.getItem.mockImplementation(() => {
      throw new Error("storage unavailable");
    });
    expect(themeAdapter.load()).toBe("system");
  });
});

describe("themeAdapter.save", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("writes the preference under the theme key", () => {
    const fake = fakeWindow();
    themeAdapter.save("dark");
    expect(fake.localStorage.setItem).toHaveBeenCalledWith(THEME_STORAGE_KEY, "dark");
    expect(fake.store.get(THEME_STORAGE_KEY)).toBe("dark");
  });

  it("swallows storage failures (best-effort persistence)", () => {
    const fake = fakeWindow();
    fake.localStorage.setItem.mockImplementation(() => {
      throw new Error("storage unavailable");
    });
    expect(() => themeAdapter.save("light")).not.toThrow();
  });
});

describe("themeAdapter.subscribe", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("fires on a matching storage event and ignores other keys", () => {
    const fake = fakeWindow();
    const onPreference = vi.fn();
    const unsubscribe = themeAdapter.subscribe?.(onPreference);
    expect(unsubscribe).toBeTypeOf("function");

    dispatchStorage(fake, "some-other-key", "dark");
    expect(onPreference).not.toHaveBeenCalled();

    dispatchStorage(fake, THEME_STORAGE_KEY, "light");
    expect(onPreference).toHaveBeenCalledWith("light");

    dispatchStorage(fake, THEME_STORAGE_KEY, "bogus");
    expect(onPreference).toHaveBeenLastCalledWith("system");
  });

  it("unsubscribe removes the listener", () => {
    const fake = fakeWindow();
    const onPreference = vi.fn();
    const unsubscribe = themeAdapter.subscribe?.(onPreference);
    expect(unsubscribe).toBeTypeOf("function");

    unsubscribe?.();
    expect(fake.removeEventListener).toHaveBeenCalledWith("storage", expect.any(Function));
    expect(fake.listeners.size).toBe(0);

    dispatchStorage(fake, THEME_STORAGE_KEY, "dark");
    expect(onPreference).not.toHaveBeenCalled();
  });
});
