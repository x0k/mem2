import { beforeEach, describe, expect, it, vi } from "vitest";

const store: Record<string, unknown> = {};

vi.stubGlobal("browser", {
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
    // The settings reader clears a stale auth block after a credential change.
    onChanged: { addListener: () => {} },
  },
  runtime: { getURL: (path: string) => `chrome-extension://test/${path}` },
});

const { DEFAULT_SETTINGS, defaultPipeline } = await import("../src/settings");
const {
  SETTINGS_EXTERNAL_ID,
  pushSettingsBackup,
  pullSettingsBackup,
  pullSettingsBackupIfPresent,
  autoPushSettings,
  readSyncedAt,
  registriesFromBackup,
  settingsBackup,
  settingsBackupFrom,
} = await import("../src/sync");

function settings() {
  return {
    ...DEFAULT_SETTINGS,
    serverUrl: "https://mem2.test",
    apiKey: "mem2_secret",
    pipeline: defaultPipeline(),
  };
}

beforeEach(() => {
  for (const key of Object.keys(store)) delete store[key];
  vi.unstubAllGlobals();
  vi.stubGlobal("browser", {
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
      onChanged: { addListener: () => {} },
    },
    runtime: { getURL: (path: string) => `chrome-extension://test/${path}` },
  });
});

describe("settingsBackup", () => {
  it("never includes the API key", () => {
    const backup = settingsBackup(settings(), []);
    expect(backup.settings).not.toHaveProperty("apiKey");
    expect(JSON.stringify(backup)).not.toContain("mem2_secret");
  });

  it("keeps the local auto-sync switch out of the backup", () => {
    const backup = settingsBackup({ ...settings(), autoSync: true }, []);
    expect(backup.settings).not.toHaveProperty("autoSync");
  });

  it("accepts an older export with settings at the root", () => {
    const parsed = settingsBackupFrom({
      serverUrl: "https://mem2.test",
      autoCapture: false,
      delaySeconds: 1,
      recaptureMinutes: 5,
      pipeline: defaultPipeline(),
    });
    expect(parsed.settings.autoCapture).toBe(false);
    expect(parsed.registries).toBeNull();
  });

  it("rejects a backup without a pipeline", () => {
    expect(() => settingsBackupFrom({ settings: { autoCapture: true } })).toThrow(/pipeline/);
  });

  it("repairs registry ids and timestamps", () => {
    const registries = registriesFromBackup([
      { name: "docs", patterns: ["https://docs.example/*"] },
    ]);
    expect(registries[0].id).toBeTruthy();
    expect(registries[0].addedAt).toBeGreaterThan(0);
  });
});

/** The generated client calls `fetch` with a single `Request` argument. */
function asRequest(input: RequestInfo | URL, init?: RequestInit): Request {
  return input instanceof Request ? input : new Request(input, init);
}

describe("server sync", () => {
  it("stores settings as one verbatim document under a stable key", async () => {
    store["mem2.settings"] = settings();
    const calls: { url: string; bodyText: string }[] = [];
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const request = asRequest(input, init);
      calls.push({ url: request.url, bodyText: await request.text() });
      return new Response(JSON.stringify({ status: "created" }), { status: 201 });
    });

    await pushSettingsBackup();

    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe("https://mem2.test/api/v1/documents");
    const body = JSON.parse(calls[0].bodyText);
    expect(body.external_id).toBe(SETTINGS_EXTERNAL_ID);
    expect(body.processing).toBe("verbatim");
    expect(body.source_type).toBe("other");
    expect(body.url).toBe("chrome-extension://test/options.html");
    const stored = JSON.parse(body.body);
    expect(stored.settings).not.toHaveProperty("apiKey");
    expect(JSON.stringify(stored)).not.toContain("mem2_secret");
  });

  it("reads the document back by external_id instead of by URL", async () => {
    store["mem2.settings"] = settings();
    const backup = settingsBackup(settings(), []);
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = asRequest(input, init).url;
      calls.push(url);
      if (url.includes("/documents?")) {
        return new Response(JSON.stringify({ documents: [{ id: "doc-1" }] }), { status: 200 });
      }
      return new Response(JSON.stringify({ body: JSON.stringify(backup) }), { status: 200 });
    });

    const data = await pullSettingsBackup();

    expect(calls[0]).toContain(`external_id=${encodeURIComponent(SETTINGS_EXTERNAL_ID)}`);
    expect(calls[1]).toBe("https://mem2.test/api/v1/documents/doc-1");
    expect(settingsBackupFrom(data).settings.serverUrl).toBe("https://mem2.test");
  });

  it("returns null when the server has no settings document", async () => {
    store["mem2.settings"] = settings();
    vi.stubGlobal("fetch", async () => {
      return new Response(JSON.stringify({ documents: [] }), { status: 200 });
    });

    await expect(pullSettingsBackupIfPresent()).resolves.toBeNull();
  });

  it("records the revision written to the server", async () => {
    store["mem2.settings"] = settings();
    let body: any;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      body = JSON.parse(await asRequest(input, init).text());
      return new Response(JSON.stringify({ status: "created" }), { status: 201 });
    });

    await pushSettingsBackup();

    expect(await readSyncedAt()).toBe(JSON.parse(body.body).exportedAt);
  });
});

describe("automatic sync", () => {
  it("does nothing while the switch is off", async () => {
    store["mem2.settings"] = { ...settings(), autoSync: false };
    let called = false;
    vi.stubGlobal("fetch", async () => {
      called = true;
      return new Response("{}", { status: 201 });
    });

    await expect(autoPushSettings()).resolves.toBe(false);
    expect(called).toBe(false);
  });

  it("does nothing without an API key", async () => {
    store["mem2.settings"] = { ...settings(), autoSync: true, apiKey: "" };
    let called = false;
    vi.stubGlobal("fetch", async () => {
      called = true;
      return new Response("{}", { status: 201 });
    });

    await expect(autoPushSettings()).resolves.toBe(false);
    expect(called).toBe(false);
  });

  it("uploads after a local change when enabled", async () => {
    store["mem2.settings"] = { ...settings(), autoSync: true };
    vi.stubGlobal("fetch", async () => {
      return new Response(JSON.stringify({ status: "created" }), { status: 201 });
    });

    await expect(autoPushSettings()).resolves.toBe(true);
    expect(await readSyncedAt()).toBeTruthy();
  });
});
