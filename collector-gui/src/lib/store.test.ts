import { describe, expect, it } from "vitest";

import type { CollectorConfig } from "#lib/tauri";

import {
  connectionConfigured,
  errorMessage,
  normalizeConfig,
  plainStats,
  statsSummary,
} from "./store.svelte";

const cfg = (partial: Record<string, unknown>): CollectorConfig =>
  partial as unknown as CollectorConfig;

describe("normalizeConfig", () => {
  it("canonicalizes the default interval and fills missing sections", () => {
    const normalized = normalizeConfig(cfg({}));
    expect(normalized.interval_secs).toBe(300);
    expect(normalized.server).toEqual({});
    expect(normalized.tools).toEqual({ stt: {}, commands: {} });
    expect(normalized.sources).toEqual([]);
  });

  it("preserves an explicit interval and fills source defaults", () => {
    const normalized = normalizeConfig(
      cfg({
        interval_secs: 900,
        sources: [{ type: "folder", path: "~/Documents" }],
      }),
    );
    expect(normalized.interval_secs).toBe(900);
    expect(normalized.sources[0].type).toBe("folder");
    expect(normalized.sources[0].rules).toEqual([]);
    expect(normalized.sources[0].pdf_passwords).toEqual({});
  });

  it("keeps explicit null interval as the canonical default", () => {
    expect(normalizeConfig(cfg({ interval_secs: null })).interval_secs).toBe(300);
  });
});

describe("connectionConfigured", () => {
  it("requires a non-blank server URL", () => {
    expect(connectionConfigured(null)).toBe(false);
    expect(connectionConfigured(cfg({ server: {} }))).toBe(false);
    expect(connectionConfigured(cfg({ server: { url: "  " } }))).toBe(false);
    expect(connectionConfigured(cfg({ server: { url: "http://127.0.0.1:8799" } }))).toBe(true);
  });
});

describe("plainStats / statsSummary", () => {
  const zero = { created: 0, updated: 0, duplicate: 0, skipped: 0, failed: 0 };

  it("plainStats lists only nonzero parts, including skipped", () => {
    expect(plainStats(zero)).toBe("Nothing new");
    expect(plainStats({ ...zero, skipped: 3 })).toBe("Skipped 3");
    expect(plainStats({ ...zero, created: 2, failed: 1 })).toBe("Added 2 · Failed 1");
  });

  it("statsSummary keeps the compact symbolic form for log lines", () => {
    expect(statsSummary({ created: 1, updated: 2, duplicate: 3, skipped: 4, failed: 5 })).toBe(
      "+1 ~2 =3 skipped 4 failed 5",
    );
  });
});

describe("errorMessage", () => {
  it("unwraps Errors, structured command errors, and falls back to String", () => {
    expect(errorMessage(new Error("boom"))).toBe("boom");
    expect(errorMessage({ kind: "io", message: "disk full", path: "/x" })).toBe("disk full");
    expect(errorMessage("plain")).toBe("plain");
    expect(errorMessage(42)).toBe("42");
  });
});
