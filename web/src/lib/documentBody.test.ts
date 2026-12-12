import { youtubeVideoId } from "mem2-ui/youtube.js";
import { describe, expect, it } from "vitest";

import { parseDocumentBody, type BodyBlock, type Segment } from "./documentBody";

const VIDEO_URL = "https://www.youtube.com/watch?v=9uJ6dYq9Jyw";

function videoBody(transcript: string, chapters?: string): string {
  return [
    "Channel: Будни Сантехника Duration: 1:06:17 · Published: 2026-12-05 · Language: en (auto-generated)",
    "",
    "Description: В этом выпуске: работаем на объектах и едем на выставку.",
    "",
    chapters ?? "Таймкоды: 00:00 Приветствие 03:54 Середина 1:03:00 Итоги",
    "",
    "Transcript: " + transcript,
  ].join("\n");
}

function captions(count: number, step = 15, text = (index: number) => `Caption ${index + 1}.`) {
  return Array.from({ length: count }, (_, index) => {
    const seconds = index * step;
    const minutes = Math.floor(seconds / 60);
    const rest = String(seconds % 60).padStart(2, "0");
    return `[${minutes}:${rest}] ${text(index)}`;
  }).join(" ");
}

function transcriptOf(blocks: BodyBlock[]) {
  const block = blocks.find((candidate) => candidate.kind === "transcript");
  if (block?.kind !== "transcript") throw new Error("expected a transcript block");
  return block;
}

function chaptersOf(blocks: BodyBlock[]) {
  const block = blocks.find((candidate) => candidate.kind === "chapters");
  if (block?.kind !== "chapters") throw new Error("expected a chapters block");
  return block;
}

function paragraphOf(blocks: BodyBlock[], index = 0) {
  const block = blocks[index];
  if (block?.kind !== "paragraph") throw new Error(`expected paragraph at ${index}`);
  return block;
}

function plainText(segments: Segment[]): string {
  return segments.map((segment) => segment.text).join("");
}

describe("youtubeVideoId", () => {
  it.each([
    ["https://www.youtube.com/watch?v=9uJ6dYq9Jyw", "9uJ6dYq9Jyw"],
    ["https://www.youtube.com/watch?v=9uJ6dYq9Jyw&t=30", "9uJ6dYq9Jyw"],
    ["https://youtu.be/9uJ6dYq9Jyw?t=4", "9uJ6dYq9Jyw"],
    ["https://www.youtube.com/shorts/abc_DEF-123", "abc_DEF-123"],
    ["https://www.youtube.com/embed/abc12345678", "abc12345678"],
    ["https://www.youtube.com/live/abc12345678?feature=share", "abc12345678"],
    ["https://music.youtube.com/watch?v=abc12345678", "abc12345678"],
    ["https://m.youtube.com/watch?v=abc12345678", "abc12345678"],
    ["https://www.youtube-nocookie.com/embed/abc12345678", "abc12345678"],
    ["https://www.youtu.be/abc12345678", "abc12345678"],
  ])("reads %s", (url, expected) => {
    expect(youtubeVideoId(url)).toBe(expected);
  });

  it.each([
    "https://example.com/watch?v=abc12345678",
    "https://www.youtube.com/watch",
    "https://www.youtube.com/watch?v=abc123",
    "https://youtu.be/",
    "https://youtu.be/abc123",
    "https://www.youtube.com/feed?v=abc12345678",
    "not a url",
    "",
    null,
    undefined,
  ])("rejects %s", (url) => {
    expect(youtubeVideoId(url)).toBeNull();
  });
});

describe("parseDocumentBody", () => {
  it("returns nothing for an empty body", () => {
    expect(parseDocumentBody("", null, "web")).toEqual([]);
    expect(parseDocumentBody("  \n\n  ", null, "web")).toEqual([]);
  });

  it("joins the lines of one captured paragraph", () => {
    const blocks = parseDocumentBody("First line\nsecond line", null, "web");
    expect(blocks).toHaveLength(1);
    expect(plainText(paragraphOf(blocks).segments)).toBe("First line second line");
  });

  it("keeps a short note as plain paragraphs without headings", () => {
    const blocks = parseDocumentBody("A Title\n\nJust a note.", null, "web");
    expect(blocks.map((block) => block.kind)).toEqual(["paragraph", "paragraph"]);
  });

  it("promotes standalone short lines to headings and linkifies URLs", () => {
    const body = [
      "Article Title",
      "",
      "Overview",
      "",
      "The body explains how it works. See https://example.com/guide.",
      "",
      "Details",
      "",
      "More text after the second heading.",
    ].join("\n");

    const blocks = parseDocumentBody(body, "https://example.com/article", "web");

    expect(blocks.map((block) => block.kind)).toEqual([
      "heading",
      "heading",
      "paragraph",
      "heading",
      "paragraph",
    ]);
    expect(blocks[0]).toEqual({ kind: "heading", text: "Article Title" });

    const paragraph = paragraphOf(blocks, 2);
    expect(paragraph.segments).toEqual([
      { text: "The body explains how it works. See " },
      { text: "https://example.com/guide", href: "https://example.com/guide" },
      { text: "." },
    ]);
  });

  it("leaves trailing punctuation out of links", () => {
    const blocks = parseDocumentBody(
      "Read https://example.com/a, https://example.com/b; and https://example.com/c.",
      null,
      "web",
    );

    const links = paragraphOf(blocks).segments.filter((segment) => segment.href);
    expect(links.map((segment) => segment.href)).toEqual([
      "https://example.com/a",
      "https://example.com/b",
      "https://example.com/c",
    ]);
    expect(plainText(paragraphOf(blocks).segments)).toBe(
      "Read https://example.com/a, https://example.com/b; and https://example.com/c.",
    );
  });

  it("does not treat bracketed timecodes in non-video documents specially", () => {
    const blocks = parseDocumentBody("A note: [0:00] one, [0:20] two, [0:32] three.", null, "web");
    const segments = paragraphOf(blocks).segments;
    expect(segments.some((segment) => segment.href)).toBe(false);
    expect(plainText(segments)).toBe("A note: [0:00] one, [0:20] two, [0:32] three.");
  });

  it("does not turn chapter-like lines in non-video documents into a list", () => {
    const blocks = parseDocumentBody("Sections 00:00, 01:00 and 02:00.", null, "web");
    expect(blocks).toHaveLength(1);
    expect(blocks[0].kind).toBe("paragraph");
  });

  describe("video bodies", () => {
    it("does not link the duration in the header", () => {
      const blocks = parseDocumentBody(videoBody(captions(3)), VIDEO_URL, "video");
      const header = paragraphOf(blocks);
      expect(plainText(header.segments)).toContain("Duration: 1:06:17");
      expect(header.segments.some((segment) => segment.href)).toBe(false);
    });

    it("splits a transcript into one caption per timestamp and links each one", () => {
      const blocks = parseDocumentBody(videoBody(captions(3)), VIDEO_URL, "video");
      const transcript = transcriptOf(blocks);
      const rows = transcript.paragraphs.flatMap((paragraph) => paragraph.captions);

      expect(rows.map((row) => row.label)).toEqual(["0:00", "0:15", "0:30"]);
      expect(rows.map((row) => row.href)).toEqual([
        `${VIDEO_URL}&t=0s`,
        `${VIDEO_URL}&t=15s`,
        `${VIDEO_URL}&t=30s`,
      ]);
      expect(rows[0].segments).toEqual([{ text: "Caption 1. " }]);
    });

    it("starts a new paragraph after about a minute", () => {
      const blocks = parseDocumentBody(videoBody(captions(12)), VIDEO_URL, "video");
      const paragraphs = transcriptOf(blocks).paragraphs;

      expect(paragraphs.map((paragraph) => paragraph.captions.length)).toEqual([4, 4, 4]);
    });

    it("starts a new paragraph once the text gets long enough", () => {
      const long = (index: number) => `Caption ${index + 1} ${"word ".repeat(55)}`;
      const blocks = parseDocumentBody(videoBody(captions(8, 5, long)), VIDEO_URL, "video");
      const paragraphs = transcriptOf(blocks).paragraphs;

      expect(paragraphs.map((paragraph) => paragraph.captions.length)).toEqual([2, 2, 2, 2]);
    });

    it("understands hour-long timestamps", () => {
      const blocks = parseDocumentBody(
        videoBody("[0:00] Start. [59:59] Just before. [1:02:33] Later. [12:00:00] Much later."),
        VIDEO_URL,
        "video",
      );
      const rows = transcriptOf(blocks).paragraphs.flatMap((paragraph) => paragraph.captions);

      expect(rows.map((row) => row.label)).toEqual(["0:00", "59:59", "1:02:33", "12:00:00"]);
      expect(rows.map((row) => row.href)).toEqual([
        `${VIDEO_URL}&t=0s`,
        `${VIDEO_URL}&t=3599s`,
        `${VIDEO_URL}&t=3753s`,
        `${VIDEO_URL}&t=43200s`,
      ]);
    });

    it("renders chapters as a list with seek links", () => {
      const blocks = parseDocumentBody(
        videoBody(
          captions(2),
          "Таймкоды: 00:00 Приветствие и обзор 03:54 Дымоход и котлы 1:03:00 Итоги монтажа",
        ),
        VIDEO_URL,
        "video",
      );
      const chapters = chaptersOf(blocks);

      expect(chapters.lead).toEqual([{ text: "Таймкоды:" }]);
      expect(chapters.rows.map((row) => row.label)).toEqual(["00:00", "03:54", "1:03:00"]);
      expect(chapters.rows.map((row) => plainText(row.segments))).toEqual([
        "Приветствие и обзор",
        "Дымоход и котлы",
        "Итоги монтажа",
      ]);
      expect(chapters.rows.map((row) => row.href)).toEqual([
        `${VIDEO_URL}&t=0s`,
        `${VIDEO_URL}&t=234s`,
        `${VIDEO_URL}&t=3780s`,
      ]);
    });

    it("still splits transcripts when the video is not on YouTube", () => {
      const blocks = parseDocumentBody(videoBody(captions(2)), "https://vimeo.com/123", "video");
      const rows = transcriptOf(blocks).paragraphs.flatMap((paragraph) => paragraph.captions);

      expect(rows.map((row) => row.label)).toEqual(["0:00", "0:15"]);
      expect(rows.every((row) => row.href === undefined)).toBe(true);
    });

    it("linkifies URLs inside captions", () => {
      const blocks = parseDocumentBody(
        videoBody("[0:00] Ссылка: https://boiler.club и всё."),
        VIDEO_URL,
        "video",
      );
      const [row] = transcriptOf(blocks).paragraphs[0].captions;

      expect(row.segments).toEqual([
        { text: "Ссылка: " },
        { text: "https://boiler.club", href: "https://boiler.club" },
        { text: " и всё. " },
      ]);
    });
  });
});
