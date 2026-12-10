import { describe, expect, it } from "vitest";

import { youtubeAdapter } from "../src/adapters/youtube";
import {
  buildYouTubeDocument,
  canonicalWatchUrl,
  formatDuration,
  isYouTubeUrl,
  transcriptLines,
  youtubeVideoId,
} from "../src/youtube";

describe("YouTube URLs", () => {
  it("recognises YouTube hosts", () => {
    expect(isYouTubeUrl("https://www.youtube.com/watch?v=dQw4w9WgXcQ")).toBe(true);
    expect(isYouTubeUrl("https://example.com/watch?v=dQw4w9WgXcQ")).toBe(false);
    expect(isYouTubeUrl("not a url")).toBe(false);
  });

  it("extracts the video id from every link form", () => {
    const id = "dQw4w9WgXcQ";
    expect(youtubeVideoId(`https://www.youtube.com/watch?v=${id}`)).toBe(id);
    expect(youtubeVideoId(`https://youtu.be/${id}`)).toBe(id);
    expect(youtubeVideoId(`https://www.youtube.com/shorts/${id}`)).toBe(id);
    expect(youtubeVideoId(`https://www.youtube.com/embed/${id}`)).toBe(id);
    expect(youtubeVideoId("https://www.youtube.com/")).toBeNull();
    expect(youtubeVideoId("https://www.youtube.com/@channel")).toBeNull();
  });

  it("builds one canonical watch URL", () => {
    expect(canonicalWatchUrl("dQw4w9WgXcQ")).toBe("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
  });
});

describe("formatDuration", () => {
  it("formats minutes and hours", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(65)).toBe("1:05");
    expect(formatDuration(3_725)).toBe("1:02:05");
  });
});

describe("transcriptLines", () => {
  it("groups segments by time gap and line length", () => {
    const lines = transcriptLines([
      { startMs: 0, text: "one" },
      { startMs: 1_000, text: "two" },
      { startMs: 40_000, text: "later" },
    ]);
    expect(lines).toEqual(["[0:00] one two", "[0:40] later"]);
  });

  it("ignores empty segments", () => {
    expect(
      transcriptLines([
        { startMs: 0, text: "  " },
        { startMs: 1_000, text: "kept" },
      ]),
    ).toEqual(["[0:01] kept"]);
  });
});

describe("buildYouTubeDocument", () => {
  it("includes metadata and a timestamped transcript", () => {
    const doc = buildYouTubeDocument({
      videoId: "dQw4w9WgXcQ",
      title: "A video",
      channel: "A channel",
      durationSeconds: 65,
      published: "2024-01-02T10:00:00Z",
      language: "en",
      automatic: true,
      segments: [{ startMs: 0, text: "hello" }],
    });
    expect(doc.title).toBe("A video");
    expect(doc.url).toBe("https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    expect(doc.body).toContain("Channel: A channel");
    expect(doc.body).toContain("Duration: 1:05");
    expect(doc.body).toContain("Published: 2024-01-02");
    expect(doc.body).toContain("Language: en (auto-generated)");
    expect(doc.body).toContain("Transcript:");
    expect(doc.body).toContain("[0:00] hello");
  });

  it("reports the transcript line count as quality paragraphs", () => {
    const doc = youtubeAdapter.format(
      {
        videoId: "dQw4w9WgXcQ",
        title: "A video",
        channel: "",
        description: "",
        durationSeconds: 0,
        published: "",
        language: "",
        automatic: false,
        segments: [
          { startMs: 0, text: "one" },
          { startMs: 40_000, text: "two" },
          { startMs: 80_000, text: "three" },
        ],
        error: "",
      },
      "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
    );
    expect(doc.quality.paragraphs).toBe(3);
    expect(doc.quality.linkDensity).toBe(0);
  });

  it("records an unavailable transcript", () => {
    const doc = buildYouTubeDocument({
      videoId: "dQw4w9WgXcQ",
      error: "no caption track is available",
    });
    expect(doc.body).toContain("Transcript: unavailable — no caption track is available.");
  });
});
