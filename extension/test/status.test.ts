import { describe, expect, it } from "vitest";

import {
  actionIcon,
  capturedStatus,
  errorStatus,
  offStatus,
  pageStatus,
  queuedStatus,
  readyStatus,
  skippedStatus,
  type PageStatusInput,
} from "../src/status";

const ready: PageStatusInput = {
  configured: true,
  hasPermission: true,
  apiKeySet: true,
  autoCapture: true,
  authError: null,
  supported: true,
  verdict: { allowed: true, reason: "" },
};

describe("toolbar status", () => {
  it("shows an undotted icon when automatic capture cannot run", () => {
    for (const input of [
      { ...ready, configured: false },
      { ...ready, hasPermission: false },
      { ...ready, apiKeySet: false },
      { ...ready, autoCapture: false },
      { ...ready, supported: false },
    ]) {
      const state = pageStatus(input);
      expect(state.status).toBe("off");
      expect(state.badge).toBe("");
      expect(actionIcon(state.status)["16"]).toBe("icons/base-16.png");
    }
  });

  it("prioritises a rejected key over the other off states", () => {
    const state = pageStatus({
      ...ready,
      apiKeySet: false,
      authError: "API key revoked or invalid",
    });
    expect(state.status).toBe("error");
    expect(state.badge).toBe("!");
    expect(state.title).toContain("API key revoked or invalid");
  });

  it("uses a green dot for a page that qualifies", () => {
    const state = pageStatus(ready);
    expect(state.status).toBe("ready");
    expect(state.badge).toBe("");
    expect(state.title).toContain("qualifies for automatic capture");
    expect(actionIcon(state.status)["32"]).toBe("icons/ready-32.png");
  });

  it("uses a gray dash for a page a rule skips", () => {
    const state = pageStatus({
      ...ready,
      verdict: { allowed: false, reason: "blocked by *://example.com/*" },
    });
    expect(state.status).toBe("skip");
    expect(state.badge).toBe("–");
    expect(state.title).toContain("blocked by *://example.com/*");
    expect(actionIcon(state.status)["16"]).toBe("icons/skip-16.png");
  });

  it("falls back to a skip when no verdict was computed", () => {
    const state = pageStatus({ ...ready, verdict: null });
    expect(state.status).toBe("skip");
    expect(state.title).toContain("not eligible for automatic capture");
  });

  it("distinguishes captured, queued and failed outcomes", () => {
    expect(capturedStatus()).toMatchObject({
      status: "captured",
      badge: "✓",
    });
    expect(queuedStatus()).toMatchObject({ status: "queued", badge: "…" });
    expect(errorStatus("network: down")).toMatchObject({
      status: "error",
      badge: "!",
    });
    expect(actionIcon("captured")["16"]).toBe("icons/ready-16.png");
    expect(actionIcon("queued")["16"]).toBe("icons/queued-16.png");
    expect(actionIcon("error")["16"]).toBe("icons/error-16.png");
  });

  it("prefixes every tooltip with the extension name", () => {
    for (const state of [
      offStatus("off"),
      readyStatus(),
      skippedStatus("too short"),
      queuedStatus(),
      capturedStatus(),
      errorStatus("failed"),
    ]) {
      expect(state.title).toMatch(/^mem2 Capture(?: — .+)?\.?$/);
    }
  });
});
