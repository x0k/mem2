import { beforeEach, describe, expect, it, vi } from "vitest";

const store: Record<string, unknown> = {};

vi.stubGlobal("chrome", {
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
  },
});

const {
  MAX_ATTEMPTS,
  enqueue,
  isAuthStatus,
  isRetryableStatus,
  readQueue,
  retryDelay,
} = await import("../src/queue");

beforeEach(() => {
  for (const key of Object.keys(store)) delete store[key];
});

describe("retryDelay", () => {
  it("starts at 30 seconds and doubles", () => {
    expect(retryDelay(1)).toBe(30_000);
    expect(retryDelay(2)).toBe(60_000);
    expect(retryDelay(3)).toBe(120_000);
  });

  it("caps at six hours", () => {
    expect(retryDelay(MAX_ATTEMPTS)).toBe(6 * 60 * 60 * 1000);
    expect(retryDelay(100)).toBe(6 * 60 * 60 * 1000);
  });
});

describe("status classification", () => {
  it("retries transient failures but not auth or validation errors", () => {
    expect(isRetryableStatus(408)).toBe(true);
    expect(isRetryableStatus(429)).toBe(true);
    expect(isRetryableStatus(500)).toBe(true);
    expect(isRetryableStatus(400)).toBe(false);
    expect(isRetryableStatus(401)).toBe(false);
  });

  it("treats only 401 and 403 as auth failures", () => {
    expect(isAuthStatus(401)).toBe(true);
    expect(isAuthStatus(403)).toBe(true);
    expect(isAuthStatus(500)).toBe(false);
  });
});

describe("enqueue", () => {
  const payload = {
    body: "A page body",
    url: "https://example.com/page",
    source_type: "web",
  };

  it("replaces the queued copy of the same URL and keeps the idempotency key", async () => {
    const first = await enqueue({ payload, url: payload.url });
    const second = await enqueue({ payload, url: payload.url });

    expect(second.key).toBe(first.key);
    expect(second.id).not.toBe(first.id);
    expect(await readQueue()).toHaveLength(1);
  });

  it("gives a changed body a fresh key", async () => {
    const first = await enqueue({ payload, url: payload.url });
    const changed = await enqueue({
      payload: { ...payload, body: "A different body" },
      url: payload.url,
    });

    expect(changed.key).not.toBe(first.key);
    expect(await readQueue()).toHaveLength(1);
    expect((await readQueue())[0].payload.body).toBe("A different body");
  });

  it("keeps distinct selections that have no URL", async () => {
    await enqueue({ payload: { body: "one", source_type: "note" } });
    await enqueue({ payload: { body: "two", source_type: "note" } });
    expect(await readQueue()).toHaveLength(2);
  });
});
