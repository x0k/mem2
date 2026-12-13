import { beforeEach, describe, expect, it, vi } from "vitest";

const store: Record<string, unknown> = {};
const sessionStore: Record<string, unknown> = {};

function mockBrowser() {
  return {
    storage: {
      local: {
        get: async (key: string) => ({ [key]: store[key] }),
        set: async (values: Record<string, unknown>) => {
          Object.assign(store, values);
        },
        remove: async (key: string) => {
          delete store[key];
        },
      },
      // The seen map and the skip map are session state: they live in
      // `storage.session`, which this mock clears like a browser restart.
      session: {
        get: async (key: string) => ({ [key]: sessionStore[key] }),
        set: async (values: Record<string, unknown>) => {
          Object.assign(sessionStore, values);
        },
        remove: async (key: string) => {
          delete sessionStore[key];
        },
      },
      onChanged: { addListener: () => {} },
    },
    runtime: { getURL: (path: string) => `chrome-extension://test/${path}` },
  };
}

vi.stubGlobal("browser", mockBrowser());

const {
  AUTH_BLOCK_KEY,
  DEFAULT_SETTINGS,
  LAST_KEY,
  SETTINGS_KEY,
  authBlocked,
  blockAuth,
  clearAuthBlock,
  clearSkipped,
  defaultPipeline,
  getSettings,
  keyFingerprint,
  markSeen,
  markSkipped,
  readAuthBlock,
  readLast,
  readSkipped,
  recordLast,
  saveSettings,
  visitBucket,
} = await import("../src/settings");

const SERVER = "https://mem2.test";
const KEY = "mem2_secret";
const PAGE = "https://example.com/article";
const OTHER_PAGE = "https://example.com/other";
const VIDEO_TAB = "https://youtu.be/dQw4w9WgXcQ";
const VIDEO_WATCH = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
const MINUTE = 60_000;

function settings() {
  return {
    ...DEFAULT_SETTINGS,
    serverUrl: SERVER,
    apiKey: KEY,
    pipeline: defaultPipeline(),
  };
}

beforeEach(() => {
  for (const key of Object.keys(store)) delete store[key];
  for (const key of Object.keys(sessionStore)) delete sessionStore[key];
  vi.unstubAllGlobals();
  vi.stubGlobal("browser", mockBrowser());
  // Visit buckets and skip expiry are measured against the clock.
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-01-01T12:00:00.000Z"));
});

describe("getSettings and saveSettings", () => {
  it("returns the defaults when nothing is stored", async () => {
    const loaded = await getSettings();
    expect(loaded.serverUrl).toBe(DEFAULT_SETTINGS.serverUrl);
    expect(loaded.apiKey).toBe("");
    expect(loaded.autoCapture).toBe(true);
    expect(loaded.delaySeconds).toBe(DEFAULT_SETTINGS.delaySeconds);
    expect(loaded.recaptureMinutes).toBe(DEFAULT_SETTINGS.recaptureMinutes);
    expect(loaded.autoSync).toBe(false);
    expect(loaded.pipeline.nodes.length).toBeGreaterThan(0);
  });

  it("round-trips what saveSettings wrote", async () => {
    await saveSettings({ ...settings(), autoCapture: false, delaySeconds: 5, autoSync: true });
    const loaded = await getSettings();
    expect(loaded.serverUrl).toBe(SERVER);
    expect(loaded.apiKey).toBe(KEY);
    expect(loaded.autoCapture).toBe(false);
    expect(loaded.delaySeconds).toBe(5);
    expect(loaded.recaptureMinutes).toBe(DEFAULT_SETTINGS.recaptureMinutes);
    expect(loaded.autoSync).toBe(true);
    expect(loaded.pipeline.nodes.map((node) => node.id)).toEqual(
      settings().pipeline.nodes.map((node) => node.id),
    );
  });

  it("trims the server URL and drops trailing slashes", async () => {
    store[SETTINGS_KEY] = { serverUrl: "  https://mem2.test///  ", apiKey: "  spaced key  " };
    const loaded = await getSettings();
    expect(loaded.serverUrl).toBe(SERVER);
    expect(loaded.apiKey).toBe("spaced key");
  });

  it("clamps out-of-range numbers instead of trusting the store", async () => {
    store[SETTINGS_KEY] = { delaySeconds: 999, recaptureMinutes: -5, autoCapture: "yes" };
    const loaded = await getSettings();
    expect(loaded.delaySeconds).toBe(15);
    expect(loaded.recaptureMinutes).toBe(0);
    expect(loaded.autoCapture).toBe(true);
  });

  it("falls back to the default graph when the stored pipeline is corrupt", async () => {
    store[SETTINGS_KEY] = { serverUrl: SERVER, pipeline: { nodes: "not a graph" } };
    const loaded = await getSettings();
    expect(loaded.pipeline.nodes.map((node) => node.id)).toEqual(
      defaultPipeline().nodes.map((node) => node.id),
    );
  });
});

describe("auth block", () => {
  it("blocks the exact key and server the server rejected", async () => {
    await blockAuth(KEY, SERVER, "key revoked");
    const block = await authBlocked(KEY, SERVER);
    expect(block).not.toBeNull();
    expect(block?.message).toBe("key revoked");
    expect(block?.at).toBe(Date.now());
    expect(await readAuthBlock()).not.toBeNull();
  });

  it("is cleared by clearAuthBlock", async () => {
    await blockAuth(KEY, SERVER, "key revoked");
    await clearAuthBlock();
    expect(await authBlocked(KEY, SERVER)).toBeNull();
    expect(await readAuthBlock()).toBeNull();
  });

  it("does not apply to a different API key", async () => {
    await blockAuth(KEY, SERVER, "key revoked");
    expect(await authBlocked("another_key", SERVER)).toBeNull();
    // Checking the block also drops the stale entry: a new key may retry.
    expect(await readAuthBlock()).toBeNull();
  });

  it("does not apply to a different server", async () => {
    await blockAuth(KEY, SERVER, "key revoked");
    expect(await authBlocked(KEY, "https://other.test")).toBeNull();
  });

  it("clears a stale block when the saved settings name a new credential", async () => {
    await blockAuth(KEY, SERVER, "key revoked");
    store[SETTINGS_KEY] = { serverUrl: SERVER, apiKey: "fresh_key" };
    await getSettings();
    expect(await readAuthBlock()).toBeNull();
  });

  it("keeps the block while the settings still name the rejected credential", async () => {
    await blockAuth(KEY, SERVER, "key revoked");
    store[SETTINGS_KEY] = { serverUrl: SERVER, apiKey: KEY };
    await getSettings();
    expect(await readAuthBlock()).not.toBeNull();
  });

  it("fingerprints the key and the server together, and never keeps the key", async () => {
    const fingerprint = await keyFingerprint(KEY, SERVER);
    expect(fingerprint).toMatch(/^[0-9a-f]{64}$/);
    expect(fingerprint).toBe(await keyFingerprint(KEY, "https://mem2.test///"));
    expect(fingerprint).not.toBe(await keyFingerprint(KEY, "https://other.test"));
    expect(fingerprint).not.toBe(await keyFingerprint("other_key", SERVER));

    await blockAuth(KEY, SERVER, "key revoked");
    expect(JSON.stringify(store[AUTH_BLOCK_KEY])).not.toContain(KEY);
  });

  it("reports nothing when the store holds no block", async () => {
    expect(await readAuthBlock()).toBeNull();
    expect(await authBlocked(KEY, SERVER)).toBeNull();
  });
});

describe("visitBucket and markSeen", () => {
  it("calls an unseen URL a new visit", async () => {
    expect(await visitBucket(PAGE, 60)).toBe("new");
  });

  it("groups visits inside one bucket as the same encounter", async () => {
    await markSeen(PAGE);
    expect(await visitBucket(PAGE, 60)).toBe("same");
    vi.advanceTimersByTime(59 * MINUTE);
    expect(await visitBucket(PAGE, 60)).toBe("same");
  });

  it("opens a new bucket once the recapture window passes", async () => {
    await markSeen(PAGE);
    vi.advanceTimersByTime(61 * MINUTE);
    expect(await visitBucket(PAGE, 60)).toBe("new");
  });

  it("treats recaptureMinutes 0 as once per browser session", async () => {
    await markSeen(PAGE);
    vi.advanceTimersByTime(30 * 24 * 60 * MINUTE);
    expect(await visitBucket(PAGE, 0)).toBe("same");
  });

  it("reads without refreshing the recorded visit", async () => {
    await markSeen(PAGE);
    vi.advanceTimersByTime(30 * MINUTE);
    // A preview read leaves the recorded visit where it was.
    expect(await visitBucket(PAGE, 20)).toBe("new");
    expect(await visitBucket(PAGE, 60)).toBe("same");
    expect(await visitBucket(PAGE, 60)).toBe("same");
    vi.advanceTimersByTime(40 * MINUTE);
    expect(await visitBucket(PAGE, 60)).toBe("new");
  });

  it("a refresh extends the bucket", async () => {
    await markSeen(PAGE);
    vi.advanceTimersByTime(30 * MINUTE);
    expect(await visitBucket(PAGE, 60, true)).toBe("same");
    // The anchor moved to this visit, so a page left open stays in the bucket.
    vi.advanceTimersByTime(50 * MINUTE);
    expect(await visitBucket(PAGE, 60)).toBe("same");
  });

  it("buckets every URL form it is given", async () => {
    await markSeen([VIDEO_TAB, VIDEO_WATCH]);
    // Asked about the watch URL alone, this visit is already known.
    expect(await visitBucket(VIDEO_WATCH, 60)).toBe("same");
    expect(await visitBucket(VIDEO_TAB, 60)).toBe("same");
  });

  it("ignores URLs that are not web addresses", async () => {
    await markSeen("chrome://extensions");
    expect(await visitBucket("chrome://extensions", 60)).toBe("new");
    expect(await visitBucket("", 60)).toBe("new");
  });

  it("clears a recorded skip when a page is seen", async () => {
    await markSkipped(PAGE, "quality too low");
    expect(await readSkipped(PAGE)).not.toBeNull();
    await markSeen(PAGE);
    expect(await readSkipped(PAGE)).toBeNull();
  });
});

describe("markSkipped, readSkipped and clearSkipped", () => {
  it("explains an automatic skip for the current session", async () => {
    await markSkipped(PAGE, "below the quality gate");
    const entry = await readSkipped(PAGE);
    expect(entry?.reason).toBe("below the quality gate");
    expect(entry?.at).toBe(Date.now());
  });

  it("records the newest reason for the same URL", async () => {
    await markSkipped(PAGE, "first reason");
    vi.advanceTimersByTime(1_000);
    await markSkipped(PAGE, "second reason");
    expect((await readSkipped(PAGE))?.reason).toBe("second reason");
  });

  it("keeps other URLs' skips", async () => {
    await markSkipped(PAGE, "first reason");
    await markSkipped(OTHER_PAGE, "other reason");
    await clearSkipped(PAGE);
    expect(await readSkipped(PAGE)).toBeNull();
    expect((await readSkipped(OTHER_PAGE))?.reason).toBe("other reason");
  });

  it("forgets a skip after a day", async () => {
    await markSkipped(PAGE, "below the quality gate");
    vi.advanceTimersByTime(23 * 60 * MINUTE);
    expect(await readSkipped(PAGE)).not.toBeNull();
    vi.advanceTimersByTime(2 * 60 * MINUTE);
    expect(await readSkipped(PAGE)).toBeNull();
  });

  it("caps the reason length", async () => {
    await markSkipped(PAGE, "r".repeat(500));
    expect((await readSkipped(PAGE))?.reason).toHaveLength(160);
  });

  it("does nothing for an empty URL", async () => {
    await markSkipped("", "reason");
    expect(await readSkipped("")).toBeNull();
    await clearSkipped("");
    expect(await readSkipped("")).toBeNull();
  });
});

describe("recordLast and readLast", () => {
  it("records the last capture with a timestamp", async () => {
    await recordLast({
      mode: "manual",
      title: "An article",
      url: PAGE,
      status: "created",
      chunks: 3,
      queued: false,
    });
    const last = await readLast();
    expect(last).toEqual({
      mode: "manual",
      title: "An article",
      url: PAGE,
      status: "created",
      chunks: 3,
      queued: false,
      at: Date.now(),
    });
  });

  it("replaces the previous entry rather than collecting a history", async () => {
    await recordLast({ mode: "manual", url: PAGE, status: "created", chunks: 1 });
    vi.advanceTimersByTime(1_000);
    await recordLast({ mode: "retry", url: OTHER_PAGE, error: "offline" });
    const last = await readLast();
    expect(last?.mode).toBe("retry");
    expect(last?.error).toBe("offline");
    expect(last).not.toHaveProperty("chunks");
  });

  it("is null until something is recorded", async () => {
    expect(await readLast()).toBeNull();
    expect(store).not.toHaveProperty(LAST_KEY);
  });
});
