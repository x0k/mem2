import { describe, expect, it } from "vitest";

import type { SourceConfig, SourceKind } from "#lib/tauri";

import {
  sourceHasLocalPath,
  sourceKindLabel,
  sourcePathIsDirectory,
  sourcePathLabel,
  sourcePreviewName,
  sourceSubtitle,
} from "./sourceKind";

const ALL_KINDS: SourceKind[] = [
  "folder",
  "maildir",
  "rss",
  "imap",
  "youtube_takeout",
  "youtube_api",
];

describe("sourceHasLocalPath", () => {
  it("is true exactly for the kinds with a local path", () => {
    expect(ALL_KINDS.filter((type) => sourceHasLocalPath({ type }))).toEqual([
      "folder",
      "maildir",
      "rss",
      "youtube_takeout",
    ]);
  });
});

describe("sourcePathIsDirectory", () => {
  it("is true exactly for the directory kinds (not the RSS feed file)", () => {
    expect(ALL_KINDS.filter((type) => sourcePathIsDirectory({ type }))).toEqual([
      "folder",
      "maildir",
      "youtube_takeout",
    ]);
  });
});

function cfg(partial: Partial<SourceConfig> = {}): SourceConfig {
  return { type: "folder", rules: [], pdf_passwords: {}, ...partial };
}

describe("sourceKindLabel", () => {
  it("labels every kind and falls back to the raw kind", () => {
    expect(sourceKindLabel({ type: "folder" })).toBe("Folder");
    expect(sourceKindLabel({ type: "imap" })).toBe("Email inbox");
    expect(sourceKindLabel({ type: "youtube_api" })).toBe("YouTube channel");
    expect(sourceKindLabel({ type: "bogus" as SourceKind })).toBe("bogus");
  });
});

describe("sourcePathLabel", () => {
  it("labels each local-path kind, defaulting to Folder to watch", () => {
    expect(sourcePathLabel({ type: "rss" })).toBe("Feed file");
    expect(sourcePathLabel({ type: "maildir" })).toBe("Mail folder");
    expect(sourcePathLabel({ type: "youtube_takeout" })).toBe("Takeout file or folder");
    expect(sourcePathLabel({ type: "folder" })).toBe("Folder to watch");
    expect(sourcePathLabel({ type: "imap" })).toBe("Folder to watch");
  });
});

describe("sourceSubtitle", () => {
  it("prefers url, then path, then kind-specific locators", () => {
    expect(sourceSubtitle(cfg({ url: "https://x/feed", path: "/tmp" }))).toBe("https://x/feed");
    expect(sourceSubtitle(cfg({ path: "/tmp/vault" }))).toBe("/tmp/vault");
    expect(sourceSubtitle(cfg({ type: "imap", host: "imap.example.org" }))).toBe(
      "imap.example.org",
    );
    expect(sourceSubtitle(cfg({ type: "youtube_api", channel_id: "UCx" }))).toBe("UCx");
    expect(sourceSubtitle(cfg())).toBe("");
  });

  it("ignores wrongly-typed fields from parsed JSON", () => {
    expect(sourceSubtitle(cfg({ url: 42 as unknown as string, path: "/tmp" }))).toBe("/tmp");
  });
});

describe("sourcePreviewName", () => {
  it("uses the configured name, else `<type>-<n>` (1-based)", () => {
    expect(sourcePreviewName(cfg({ name: "inbox" }), 0)).toBe("inbox");
    expect(sourcePreviewName(cfg(), 1)).toBe("folder-2");
    expect(sourcePreviewName(cfg({ type: "imap", name: null }), 0)).toBe("imap-1");
  });
});
