import { describe, expect, it } from "vitest";

import { runPipeline, applySiteRule, matchingSiteRule } from "../src/pipeline";
import { defaultPipeline, markSeen, parsePipeline, validatePipeline } from "../src/settings";
import type {
  Decision,
  PageDocument,
  Pipeline,
  PipelineEdge,
  PipelineNode,
  Settings,
} from "../src/types";

function node(
  id: string,
  kind: PipelineNode["kind"],
  extra: Partial<PipelineNode> = {},
): PipelineNode {
  return { id, kind, position: { x: 0, y: 0 }, ...extra };
}

function edge(source: string, sourceHandle: string, target: string): PipelineEdge {
  return {
    id: `${source}-${sourceHandle}-${target}`,
    source,
    target,
    sourceHandle,
  };
}

function settings(pipeline: Pipeline): Settings {
  return {
    serverUrl: "http://127.0.0.1:8799",
    apiKey: "key",
    autoCapture: true,
    delaySeconds: 0,
    recaptureMinutes: 60,
    pipeline,
  };
}

function page(overrides: Partial<PageDocument> = {}): PageDocument {
  return {
    adapter: "generic",
    trusted: false,
    title: "Example",
    url: "https://example.com/article",
    canonicalUrl: "https://example.com/article",
    sourceType: "web",
    text: "some readable text",
    quality: { root: "body", linkDensity: 0, paragraphs: 3 },
    warnings: [],
    ...overrides,
  };
}

describe("defaultPipeline", () => {
  it("is a valid graph with three decision branches", () => {
    const pipeline = defaultPipeline();
    expect(validatePipeline(pipeline)).toEqual([]);
    const decision = pipeline.nodes.find((entry) => entry.kind === "decision");
    expect(decision).toBeTruthy();
    expect(pipeline.edges.filter((entry) => entry.source === decision?.id)).toHaveLength(3);
  });

  it("round-trips through parsePipeline", () => {
    const pipeline = defaultPipeline();
    expect(parsePipeline(pipeline)).toEqual(pipeline);
  });

  it("routes sites without empty no-op filters or a site switch", () => {
    const pipeline = defaultPipeline();
    const kinds = pipeline.nodes.map((entry) => entry.kind);
    expect(kinds).toContain("youtube");
    expect(kinds).not.toContain("switch");
    expect(kinds).not.toContain("url");
    expect(kinds).not.toContain("registry");
    const youtube = pipeline.nodes.find((entry) => entry.kind === "youtube");
    const failEdge = pipeline.edges.find(
      (entry) => entry.source === youtube?.id && entry.sourceHandle === "fail",
    );
    expect(pipeline.nodes.find((entry) => entry.id === failEdge?.target)?.kind).toBe("quality");
  });
});

describe("switch validation", () => {
  it("requires an Other edge on every switch", () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("switch", "switch", {
          cases: [{ id: "video", label: "Video", patterns: ["*://*.youtube.com/*"] }],
        }),
        node("capture", "capture"),
      ],
      edges: [edge("entry", "out", "switch"), edge("switch", "case-video", "capture")],
    };
    expect(validatePipeline(pipeline)).toContain("The switch node switch needs an Other edge.");
  });

  it("rejects duplicate case ids", () => {
    expect(() =>
      parsePipeline({
        version: 1,
        nodes: [
          {
            id: "switch",
            kind: "switch",
            position: { x: 0, y: 0 },
            cases: [
              { id: "same", patterns: ["*://a.example/*"] },
              { id: "same", patterns: ["*://b.example/*"] },
            ],
          },
        ],
        edges: [],
      }),
    ).toThrow(/Duplicate switch case id/);
  });
});

describe("runPipeline", () => {
  it("captures when the blocklist does not match", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("block", "url", {
          action: "block",
          patterns: ["*://blocked.example/*"],
        }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "blocked" }),
      ],
      edges: [
        edge("entry", "out", "block"),
        edge("block", "pass", "capture"),
        edge("block", "fail", "skip"),
      ],
    };
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://example.com/article",
      registries: [],
    });
    expect(outcome.action).toBe("capture");
    expect(outcome.steps.map((step) => step.nodeId)).toEqual(["entry", "block", "capture"]);
  });

  it("follows the fail branch of an allow node", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("allow", "url", {
          action: "allow",
          patterns: ["*://example.com/*"],
        }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "not on the allowlist" }),
      ],
      edges: [
        edge("entry", "out", "allow"),
        edge("allow", "pass", "capture"),
        edge("allow", "fail", "skip"),
      ],
    };
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://other.example/article",
      registries: [],
    });
    expect(outcome.action).toBe("skip");
    expect(outcome.reason).toBe("not on the allowlist");
  });

  it("branches to capture or skip from one filter", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("youtube", "youtube"),
        node("capture", "capture"),
        node("skip", "skip", { reason: "not a YouTube video page" }),
      ],
      edges: [
        edge("entry", "out", "youtube"),
        edge("youtube", "pass", "capture"),
        edge("youtube", "fail", "skip"),
      ],
    };
    const context = {
      settings: settings(pipeline),
      registries: [],
    };
    expect(
      (
        await runPipeline(pipeline, {
          ...context,
          url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        })
      ).action,
    ).toBe("capture");
    expect(
      (
        await runPipeline(pipeline, {
          ...context,
          url: "https://www.youtube.com/feed/subscriptions",
        })
      ).action,
    ).toBe("skip");
  });

  it("keeps YouTube videos out of the readability gate", async () => {
    const pipeline = defaultPipeline();
    const context = { settings: settings(pipeline), registries: [] };
    const video = await runPipeline(pipeline, {
      ...context,
      url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42",
    });
    const videoSteps = video.steps.map((step) => step.nodeId);
    expect(videoSteps).toContain("youtube");
    expect(videoSteps).not.toContain("quality");
    expect(videoSteps).not.toContain("decision");

    const article = await runPipeline(pipeline, {
      ...context,
      url: "https://example.com/an-article",
    });
    const articleSteps = article.steps.map((step) => step.nodeId);
    expect(articleSteps).toContain("youtube");
    expect(articleSteps).toContain("quality");
    expect(articleSteps).toContain("decision");
  });

  it("keeps YouTube hub pages silent but logs other non-video pages", async () => {
    const pipeline = defaultPipeline();
    const hub = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://www.youtube.com/feed/subscriptions",
      registries: [],
      page: page(),
      text: "some readable text",
    });
    expect(hub.silent).toBe(true);

    const article = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://example.com/an-article",
      registries: [],
      page: page({ quality: { root: "body", linkDensity: 0, paragraphs: 0 }, text: "" }),
      text: "short",
    });
    expect(article.action).toBe("skip");
    expect(article.silent).toBeFalsy();
  });

  it("routes through a switch by first matching case and default", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("switch", "switch", {
          cases: [
            {
              id: "video",
              label: "YouTube",
              patterns: ["*://*.youtube.com/*"],
            },
          ],
        }),
        node("video", "capture"),
        node("other", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "switch"),
        edge("switch", "case-video", "video"),
        edge("switch", "default", "other"),
      ],
    };
    const context = { settings: settings(pipeline), registries: [] };
    const video = await runPipeline(pipeline, {
      ...context,
      url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
    });
    expect(video.action).toBe("capture");
    expect(video.steps.map((step) => step.nodeId)).toContain("video");
    const other = await runPipeline(pipeline, {
      ...context,
      url: "https://example.com/article",
    });
    expect(other.action).toBe("capture");
    expect(other.steps.map((step) => step.nodeId)).toContain("other");
  });

  it("lets the first switch case win", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("switch", "switch", {
          cases: [
            {
              id: "narrow",
              label: "Articles",
              patterns: ["*://example.com/article/*"],
            },
            {
              id: "wide",
              label: "Everything on the site",
              patterns: ["*://example.com/*"],
            },
          ],
        }),
        node("first", "capture"),
        node("second", "capture"),
      ],
      edges: [
        edge("entry", "out", "switch"),
        edge("switch", "case-narrow", "first"),
        edge("switch", "case-wide", "second"),
        edge("switch", "default", "second"),
      ],
    };
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://example.com/article/one",
      registries: [],
    });
    expect(outcome.steps.map((step) => step.nodeId)).toContain("first");
    expect(outcome.steps.map((step) => step.nodeId)).not.toContain("second");
  });

  it("runs page-dependent nodes only when the page is available", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("quality", "quality", { minChars: 10 }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "" }),
      ],
      edges: [
        edge("entry", "out", "quality"),
        edge("quality", "pass", "capture"),
        edge("quality", "fail", "skip"),
      ],
    };
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://example.com/article",
      registries: [],
      page: page({ text: "short" }),
      text: "short",
    });
    expect(outcome.action).toBe("skip");
    expect(outcome.reason).toContain("short page");
  });

  it("follows decision skip and falls back from unsure to keep", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("decision", "decision"),
        node("capture", "capture"),
        node("skip", "skip", { reason: "the server skipped it" }),
      ],
      edges: [
        edge("entry", "out", "decision"),
        edge("decision", "keep", "capture"),
        edge("decision", "skip", "skip"),
      ],
    };
    const skipDecision: Decision = { decision: "skip", degraded: false };
    expect(
      (
        await runPipeline(pipeline, {
          settings: settings(pipeline),
          url: "https://example.com/article",
          registries: [],
          page: page(),
          text: "some readable text",
          decide: async () => skipDecision,
        })
      ).action,
    ).toBe("skip");
    expect(
      (
        await runPipeline(pipeline, {
          settings: settings(pipeline),
          url: "https://example.com/article",
          registries: [],
          page: page(),
          text: "some readable text",
          decide: async () => ({ decision: "unsure", degraded: false }),
        })
      ).action,
    ).toBe("capture");
  });

  it("always skips private addresses and the mem2 server", async () => {
    const pipeline = defaultPipeline();
    for (const url of [
      "http://127.0.0.1:3000/page",
      "http://localhost:3000/page",
      "http://127.0.0.1:8799/docs",
    ]) {
      const outcome = await runPipeline(pipeline, {
        settings: settings(pipeline),
        url,
        registries: [],
      });
      expect(outcome.action).toBe("skip");
    }
  });

  it("keeps a recapture-window skip silent", async () => {
    const pipeline = defaultPipeline();
    const url = "https://example.com/seen-window-test";
    await markSeen(url);
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url,
      registries: [],
    });
    expect(outcome.action).toBe("skip");
    expect(outcome.silent).toBe(true);
    expect(outcome.reason).toContain("recapture window");
  });

  it("treats a URL-only preview as pending rather than reading the page", async () => {
    const pipeline = defaultPipeline();
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://example.com/article",
      registries: [],
    });
    expect(outcome.action).toBe("capture");
    expect(outcome.pendingPage).toBe(true);
  });
});

describe("applySiteRule", () => {
  it("adds a block rule to block nodes and an allow rule to registry overrides", () => {
    const pipeline = defaultPipeline();
    const rules = ["*://example.com/*", "*://*.example.com/*"];

    const blocked = applySiteRule(pipeline, "block", rules);
    expect(matchingSiteRule(blocked, "https://www.example.com/a", "block")).toBe(
      "*://*.example.com/*",
    );

    const blockedAgain = applySiteRule(blocked, "block", rules);
    expect(blockedAgain).toEqual(blocked);

    const allowed = applySiteRule(blocked, "allow", rules);
    expect(matchingSiteRule(allowed, "https://www.example.com/a", "allow")).toBe(
      "*://*.example.com/*",
    );
    expect(matchingSiteRule(allowed, "https://www.example.com/a", "block")).toBeNull();

    const reblocked = applySiteRule(allowed, "block", rules);
    expect(matchingSiteRule(reblocked, "https://www.example.com/a", "block")).toBe(
      "*://*.example.com/*",
    );
    expect(matchingSiteRule(reblocked, "https://www.example.com/a", "allow")).toBeNull();
  });
});
