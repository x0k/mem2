import { describe, expect, it, vi } from "vitest";

import { applySiteRule, matchingSiteRule, runPipeline } from "../src/pipeline";
import {
  defaultPipeline,
  markSeen,
  markSkipped,
  normalizedUrl,
  parsePipeline,
  readSkipped,
  validatePipeline,
  visitBucket,
} from "../src/settings";
import type {
  CompiledRegistry,
  Decision,
  PageDocument,
  Pipeline,
  PipelineEdge,
  PipelineNode,
  Settings,
} from "../src/types";
import { canonicalWatchUrl } from "../src/youtube";

function node(
  id: string,
  kind: PipelineNode["kind"],
  extra: Record<string, unknown> = {},
): PipelineNode {
  return { id, kind, position: { x: 0, y: 0 }, ...extra } as PipelineNode;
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
    autoSync: false,
    pipeline,
  };
}

function page(overrides: Partial<PageDocument> = {}): PageDocument {
  return {
    adapter: "generic",
    trusted: false,
    title: "Example",
    url: "https://example.com/article",
    sourceType: "web",
    text: "some readable text",
    quality: { root: "body", linkDensity: 0, paragraphs: 3 },
    warnings: [],
    ...overrides,
  };
}

function registry(name: string, patterns: string[]): CompiledRegistry {
  return {
    id: name,
    name,
    patterns,
    addedAt: 0,
    tests: patterns.map((pattern) => {
      const compiled = new URLPattern(pattern);
      return (url: string) => compiled.test(url);
    }),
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

  it("wires the global lists as ordinary URL matchers", () => {
    const pipeline = defaultPipeline();
    for (const id of ["blocklist", "allowlist"]) {
      const list = pipeline.nodes.find((entry) => entry.id === id);
      expect(list?.kind).toBe("url");
      expect(list?.label).toBe(id === "blocklist" ? "Global blocklist" : "Global allowlist");
    }
    expect(pipeline.nodes.map((entry) => entry.kind)).not.toEqual(
      expect.arrayContaining(["youtube", "switch", "registry", "min-chars"]),
    );
    expect(
      pipeline.edges.find((entry) => entry.source === "entry" && entry.sourceHandle === "out")
        ?.target,
    ).toBe("blocklist");
    expect(
      pipeline.edges.find((entry) => entry.source === "blocklist" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("skip");
    expect(
      pipeline.edges.find((entry) => entry.source === "blocklist" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("seen");
    expect(
      pipeline.edges.find((entry) => entry.source === "seen" && entry.sourceHandle === "pass")
        ?.target,
    ).toBe("allowlist");
    expect(
      pipeline.edges.find((entry) => entry.source === "seen" && entry.sourceHandle === "fail")
        ?.target,
    ).toBe("skip");
    expect(
      pipeline.edges.find((entry) => entry.source === "allowlist" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("capture");
    expect(
      pipeline.edges.find((entry) => entry.source === "allowlist" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("youtube");
    const youtube = pipeline.nodes.find((entry) => entry.label === "YouTube video");
    expect(youtube?.kind).toBe("url");
    const matchEdge = pipeline.edges.find(
      (entry) => entry.source === youtube?.id && entry.sourceHandle === "match",
    );
    expect(pipeline.nodes.find((entry) => entry.id === matchEdge?.target)?.kind).toBe("capture");
    const elseEdge = pipeline.edges.find(
      (entry) => entry.source === youtube?.id && entry.sourceHandle === "else",
    );
    expect(pipeline.nodes.find((entry) => entry.id === elseEdge?.target)?.kind).toBe("quality");
  });
});

describe("validation", () => {
  it("requires a Matched edge on a URL matcher", () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("matcher", "url", { patterns: ["*://example.com/*"] }),
        node("capture", "capture"),
      ],
      edges: [edge("entry", "out", "matcher"), edge("matcher", "else", "capture")],
    };
    expect(validatePipeline(pipeline)).toContain("The URL matcher matcher needs a Matched edge.");
  });

  it("requires a Matched edge on the global blocklist matcher", () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("blocklist", "url", { patterns: [] }),
        node("capture", "capture"),
      ],
      edges: [edge("entry", "out", "blocklist")],
    };
    expect(validatePipeline(pipeline)).toContain("The URL matcher blocklist needs a Matched edge.");
  });

  it("reports unusable URL patterns on matchers", () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("matcher", "url", { patterns: ["not a pattern"] }),
        node("blocklist", "url", { patterns: ["also bad"] }),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "matcher"),
        edge("matcher", "match", "capture"),
        edge("matcher", "else", "skip"),
      ],
    };
    const errors = validatePipeline(pipeline);
    expect(errors).toContain("Not a usable URLPattern on matcher: not a pattern");
    expect(errors).toContain("Not a usable URLPattern on blocklist: also bad");
  });
});

describe("runPipeline", () => {
  it("follows Matched and Not matched from a URL matcher", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("matcher", "url", { patterns: ["*://example.com/*"] }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "not this site" }),
      ],
      edges: [
        edge("entry", "out", "matcher"),
        edge("matcher", "match", "capture"),
        edge("matcher", "else", "skip"),
      ],
    };
    const context = { settings: settings(pipeline), registries: [] };
    const matched = await runPipeline(pipeline, {
      ...context,
      url: "https://example.com/article",
    });
    expect(matched.action).toBe("capture");
    expect(matched.steps.map((step) => step.nodeId)).toEqual(["entry", "matcher", "capture"]);

    const other = await runPipeline(pipeline, { ...context, url: "https://other.example/a" });
    expect(other.action).toBe("skip");
    expect(other.reason).toBe("not this site");
  });

  it("consults the uploaded site lists on the global blocklist", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("blocklist", "url", { label: "Global blocklist", patterns: [] }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "listed" }),
      ],
      edges: [
        edge("entry", "out", "blocklist"),
        edge("blocklist", "match", "skip"),
        edge("blocklist", "else", "capture"),
      ],
    };
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://mail.example.com/inbox",
      registries: [registry("Webmail", ["*://mail.example.com/*"])],
    });
    expect(outcome.action).toBe("skip");
    expect(outcome.policy).toEqual({ action: "manual", registry: "Webmail" });
  });

  it("ignores uploaded site lists on ordinary matchers", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("matcher", "url", { patterns: ["*://example.com/*"] }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "not matched" }),
      ],
      edges: [
        edge("entry", "out", "matcher"),
        edge("matcher", "match", "capture"),
        edge("matcher", "else", "skip"),
      ],
    };
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://mail.example.com/inbox",
      registries: [registry("Webmail", ["*://mail.example.com/*"])],
    });
    expect(outcome.action).toBe("skip");
    expect(outcome.policy).toBeUndefined();
  });

  it("follows the blocklist and allowlist matcher outputs", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("blocklist", "url", { patterns: ["*://blocked.example/*"] }),
        node("allowlist", "url", { patterns: ["*://blocked.example/keep/*"] }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "blocked by the global list" }),
      ],
      edges: [
        edge("entry", "out", "blocklist"),
        edge("blocklist", "match", "allowlist"),
        edge("blocklist", "else", "capture"),
        edge("allowlist", "match", "capture"),
        edge("allowlist", "else", "skip"),
      ],
    };
    const context = { settings: settings(pipeline), registries: [] };
    const blocked = await runPipeline(pipeline, {
      ...context,
      url: "https://blocked.example/page",
    });
    expect(blocked.action).toBe("skip");
    expect(blocked.steps.map((step) => step.nodeId)).toEqual([
      "entry",
      "blocklist",
      "allowlist",
      "skip",
    ]);

    const allowed = await runPipeline(pipeline, {
      ...context,
      url: "https://blocked.example/keep/page",
    });
    expect(allowed.action).toBe("capture");
    expect(allowed.steps.some((step) => step.nodeId === "allowlist")).toBe(true);
  });

  it("lets the global allowlist bypass uploaded site lists", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("blocklist", "url", { label: "Global blocklist", patterns: [] }),
        node("allowlist", "url", {
          label: "Global allowlist",
          patterns: ["*://mail.example.com/inbox*"],
        }),
        node("capture", "capture"),
        node("skip", "skip", { reason: "listed" }),
      ],
      edges: [
        edge("entry", "out", "blocklist"),
        edge("blocklist", "match", "allowlist"),
        edge("blocklist", "else", "capture"),
        edge("allowlist", "match", "capture"),
        edge("allowlist", "else", "skip"),
      ],
    };
    const context = {
      settings: settings(pipeline),
      registries: [registry("Webmail", ["*://mail.example.com/*"])],
    };
    const allowed = await runPipeline(pipeline, {
      ...context,
      url: "https://mail.example.com/inbox",
    });
    expect(allowed.action).toBe("capture");

    const listed = await runPipeline(pipeline, {
      ...context,
      url: "https://mail.example.com/other",
    });
    expect(listed.action).toBe("skip");
  });

  it("checks uploaded site lists through the default graph's blocklist", async () => {
    const pipeline = defaultPipeline();
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://mail.example.com/inbox",
      registries: [registry("Webmail", ["*://mail.example.com/*"])],
    });
    expect(outcome.action).toBe("skip");
    expect(outcome.policy).toEqual({ action: "manual", registry: "Webmail" });
  });

  it("short-circuits the default graph on a blocklist or allowlist match", async () => {
    const base = defaultPipeline();
    const pipeline: Pipeline = {
      ...base,
      nodes: base.nodes.map((entry) => {
        if (entry.kind !== "url") return entry;
        if (entry.id === "blocklist") return { ...entry, patterns: ["*://blocked.example/*"] };
        if (entry.id === "allowlist") return { ...entry, patterns: ["*://allowed.example/*"] };
        return entry;
      }),
    };
    const context = { settings: settings(pipeline), registries: [] };

    const blocked = await runPipeline(pipeline, {
      ...context,
      url: "https://blocked.example/page",
    });
    expect(blocked.action).toBe("skip");
    expect(blocked.steps.map((step) => step.nodeId)).not.toContain("allowlist");
    expect(blocked.steps.map((step) => step.nodeId)).not.toContain("seen");

    const allowed = await runPipeline(pipeline, {
      ...context,
      url: "https://allowed.example/page",
    });
    expect(allowed.action).toBe("capture");
    const allowedSteps = allowed.steps.map((step) => step.nodeId);
    expect(allowedSteps).toContain("seen");
    expect(allowedSteps).not.toContain("youtube");
    expect(allowedSteps).not.toContain("quality");
    expect(allowedSteps).not.toContain("decision");

    const other = await runPipeline(pipeline, {
      ...context,
      url: "https://other.example/article",
    });
    expect(other.steps.map((step) => step.nodeId)).toContain("seen");
  });

  it("passes the decision node's prompt to the model caller", async () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("decision", "decision", { prompt: "keep long interviews" }),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "decision"),
        edge("decision", "keep", "capture"),
        edge("decision", "skip", "skip"),
      ],
    };
    let seen: string | undefined = "unset";
    const outcome = await runPipeline(pipeline, {
      settings: settings(pipeline),
      url: "https://example.com/article",
      registries: [],
      page: page(),
      text: "some readable text",
      decide: async (_page, _text, prompt) => {
        seen = prompt;
        return { decision: "keep", degraded: false };
      },
    });
    expect(outcome.action).toBe("capture");
    expect(seen).toBe("keep long interviews");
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

  it("keeps a same-bucket visit silent", async () => {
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
    expect(outcome.reason).toContain("visit bucket");
  });

  it("serialises concurrent seen and skip writes so no entry is lost", async () => {
    const urls = Array.from(
      { length: 8 },
      (_, index) => `https://example.com/concurrent-write-${index}`,
    );
    await Promise.all(urls.map((url) => markSeen(url)));
    for (const url of urls) {
      expect(await visitBucket(url, 60)).toBe("same");
    }
    // markSeen clears skips, so exercise the skip map separately.
    await Promise.all(urls.map((url) => markSkipped(normalizedUrl(url), "concurrent skip")));
    for (const url of urls) {
      expect(await readSkipped(normalizedUrl(url))).not.toBeNull();
    }
  });

  it("treats a visit exactly recaptureMinutes later as a new bucket", async () => {
    vi.useFakeTimers();
    try {
      const url = "https://example.com/bucket-boundary-test";
      const start = new Date("2026-01-01T13:00:00Z").getTime();
      vi.setSystemTime(start);
      await markSeen(url);

      vi.setSystemTime(start + 60 * 60_000 - 1);
      expect(await visitBucket(url, 60)).toBe("same");

      // The boundary itself is outside the bucket: "same" needs < minutes.
      vi.setSystemTime(start + 60 * 60_000);
      expect(await visitBucket(url, 60)).toBe("new");
    } finally {
      vi.useRealTimers();
    }
  });

  it("suppresses every YouTube variant after a rejection marks both keys", async () => {
    const pipeline = defaultPipeline();
    const id = "variant1234";
    // The rejection path marks the tab key and the canonical page key, as the
    // success path does. Every variant must then read as the same bucket.
    await markSeen([normalizedUrl(`https://youtu.be/${id}`), normalizedUrl(canonicalWatchUrl(id))]);
    for (const url of [
      `https://youtu.be/${id}`,
      `https://www.youtube.com/watch?v=${id}&t=42`,
      `https://www.youtube.com/shorts/${id}`,
    ]) {
      const outcome = await runPipeline(pipeline, {
        settings: settings(pipeline),
        url,
        registries: [],
      });
      expect(outcome.action).toBe("skip");
      expect(outcome.silent).toBe(true);
    }
  });

  it("refreshes the visit bucket on skipped visits", async () => {
    vi.useFakeTimers();
    try {
      const pipeline = defaultPipeline();
      const url = "https://example.com/visit-bucket-test";
      const start = new Date("2026-01-01T10:00:00Z").getTime();
      vi.setSystemTime(start);
      const run = (trackVisits: boolean) =>
        runPipeline(pipeline, {
          settings: settings(pipeline),
          url,
          registries: [],
          trackVisits,
        });

      expect((await run(true)).action).toBe("capture");
      // The capture path records the visit once the page has been stored.
      await markSeen(url);
      vi.setSystemTime(start + 50 * 60_000);
      expect((await run(true)).action).toBe("skip");
      // The skipped visit refreshed the bucket, so 40 minutes later is still
      // inside the same encounter.
      vi.setSystemTime(start + 90 * 60_000);
      expect((await run(true)).action).toBe("skip");
      // 70 minutes after the last visit starts a new bucket.
      vi.setSystemTime(start + 160 * 60_000);
      expect((await run(true)).action).toBe("capture");
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not start a bucket before the page is captured", async () => {
    vi.useFakeTimers();
    try {
      const pipeline = defaultPipeline();
      const url = "https://example.com/visit-uncaptured-test";
      const start = new Date("2026-01-01T11:00:00Z").getTime();
      vi.setSystemTime(start);
      const run = () =>
        runPipeline(pipeline, {
          settings: settings(pipeline),
          url,
          registries: [],
          trackVisits: true,
        });

      expect((await run()).action).toBe("capture");
      // A visit that never reached a successful capture does not create the
      // bucket, so the next visit is still allowed to try.
      vi.setSystemTime(start + 10 * 60_000);
      expect((await run()).action).toBe("capture");
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not refresh the visit bucket from a preview", async () => {
    vi.useFakeTimers();
    try {
      const pipeline = defaultPipeline();
      const url = "https://example.com/visit-preview-test";
      const start = new Date("2026-01-01T12:00:00Z").getTime();
      vi.setSystemTime(start);
      await markSeen(url);

      vi.setSystemTime(start + 50 * 60_000);
      expect(
        (
          await runPipeline(pipeline, {
            settings: settings(pipeline),
            url,
            registries: [],
          })
        ).action,
      ).toBe("skip");

      // A read-only preview must not keep the page in the same bucket: 70
      // minutes after the capture is a new encounter.
      vi.setSystemTime(start + 70 * 60_000);
      expect(
        (
          await runPipeline(pipeline, {
            settings: settings(pipeline),
            url,
            registries: [],
            trackVisits: true,
          })
        ).action,
      ).toBe("capture");
    } finally {
      vi.useRealTimers();
    }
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
  it("edits the pinned global lists and keeps them exclusive", () => {
    const pipeline = defaultPipeline();
    const rules = ["*://example.com/*", "*://*.example.com/*"];

    const blocked = applySiteRule(pipeline, "block", rules);
    expect(matchingSiteRule(blocked, "https://www.example.com/a", "block")).toBe(
      "*://*.example.com/*",
    );
    expect(matchingSiteRule(blocked, "https://www.example.com/a", "allow")).toBeNull();

    const blockedAgain = applySiteRule(blocked, "block", rules);
    expect(blockedAgain).toEqual(blocked);

    const allowed = applySiteRule(blocked, "allow", rules);
    expect(matchingSiteRule(allowed, "https://www.example.com/a", "allow")).toBe(
      "*://*.example.com/*",
    );
    expect(matchingSiteRule(allowed, "https://www.example.com/a", "block")).toBeNull();
  });

  it("creates the pinned nodes when an imported graph lost them", () => {
    const pipeline: Pipeline = {
      version: 1,
      nodes: [node("entry", "entry"), node("capture", "capture")],
      edges: [edge("entry", "out", "capture")],
    };
    const next = applySiteRule(pipeline, "block", ["*://example.com/*"]);
    expect(next.nodes.find((entry) => entry.id === "blocklist")?.kind).toBe("url");
    expect(next.nodes.find((entry) => entry.id === "allowlist")?.kind).toBe("url");
    expect(matchingSiteRule(next, "https://example.com/a", "block")).toBe("*://example.com/*");
  });
});

describe("legacy migration", () => {
  it("turns a YouTube node into a URL matcher", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        { id: "youtube", kind: "youtube", position: { x: 0, y: 0 } },
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "youtube"),
        edge("youtube", "pass", "capture"),
        edge("youtube", "fail", "skip"),
      ],
    });
    const matcher = pipeline.nodes.find((entry) => entry.id === "youtube");
    expect(matcher?.kind).toBe("url");
    expect(matcher?.kind === "url" ? matcher.patterns : []).toContain("*://*.youtube.com/watch*");
    expect(
      pipeline.edges.find((entry) => entry.source === "youtube" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("capture");
    expect(
      pipeline.edges.find((entry) => entry.source === "youtube" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("skip");
  });

  it("turns a switch into a chain of URL matchers", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        {
          id: "switch",
          kind: "switch",
          position: { x: 0, y: 0 },
          cases: [
            { id: "narrow", label: "Articles", patterns: ["*://example.com/article/*"] },
            { id: "wide", label: "Everything", patterns: ["*://example.com/*"] },
          ],
        },
        node("first", "capture"),
        node("second", "capture"),
      ],
      edges: [
        edge("entry", "out", "switch"),
        edge("switch", "case-narrow", "first"),
        edge("switch", "case-wide", "second"),
        edge("switch", "default", "second"),
      ],
    });
    const first = pipeline.nodes.find((entry) => entry.id === "switch");
    const second = pipeline.nodes.find((entry) => entry.label === "Everything");
    expect(first?.kind).toBe("url");
    expect(first?.kind === "url" ? first.patterns : []).toEqual(["*://example.com/article/*"]);
    expect(second?.kind).toBe("url");
    expect(
      pipeline.edges.find((entry) => entry.source === "switch" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("first");
    expect(
      pipeline.edges.find((entry) => entry.source === "switch" && entry.sourceHandle === "else")
        ?.target,
    ).toBe(second?.id);
  });

  it("maps old block and allow URL rules to the right outputs", () => {
    const blocked = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        { id: "block", kind: "url", position: { x: 0, y: 0 }, action: "block", patterns: [] },
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "block"),
        edge("block", "pass", "capture"),
        edge("block", "fail", "skip"),
      ],
    });
    expect(
      blocked.edges.find((entry) => entry.source === "block" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("skip");
    expect(
      blocked.edges.find((entry) => entry.source === "block" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("capture");

    const allowed = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        { id: "allow", kind: "url", position: { x: 0, y: 0 }, action: "allow", patterns: [] },
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "allow"),
        edge("allow", "pass", "capture"),
        edge("allow", "fail", "skip"),
      ],
    });
    expect(
      allowed.edges.find((entry) => entry.source === "allow" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("capture");
    expect(
      allowed.edges.find((entry) => entry.source === "allow" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("skip");
  });

  it("drops the registry node and folds its allow overrides into the global allowlist", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        {
          id: "registry",
          kind: "registry",
          position: { x: 0, y: 0 },
          allowPatterns: ["*://example.com/keep/*"],
        },
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "registry"),
        edge("registry", "pass", "capture"),
        edge("registry", "fail", "skip"),
      ],
    });
    expect(pipeline.nodes.find((entry) => entry.id === "registry")).toBeUndefined();
    const allowlist = pipeline.nodes.find((entry) => entry.id === "allowlist");
    expect(allowlist?.kind).toBe("url");
    expect(allowlist?.kind === "url" ? allowlist.patterns : []).toContain("*://example.com/keep/*");
    expect(
      pipeline.edges.find((entry) => entry.source === "entry" && entry.sourceHandle === "out")
        ?.target,
    ).toBe("blocklist");
    expect(
      pipeline.edges.find((entry) => entry.source === "blocklist" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("skip");
    expect(
      pipeline.edges.find((entry) => entry.source === "allowlist" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("capture");
  });

  it("folds min-chars into Readability", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        { id: "length", kind: "min-chars", position: { x: 0, y: 0 }, minChars: 1200 },
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "length"),
        edge("length", "pass", "capture"),
        edge("length", "fail", "skip"),
      ],
    });
    const quality = pipeline.nodes.find((entry) => entry.id === "length");
    expect(quality?.kind).toBe("quality");
    expect(quality?.kind === "quality" ? quality.minChars : 0).toBe(1200);
    expect(quality?.kind === "quality" ? quality.minParagraphs : 0).toBe(2);
    expect(quality?.kind === "quality" ? quality.maxLinkDensity : 0).toBe(0.55);
  });

  it("fills readability defaults for old quality nodes and rejects bad values", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("quality", "quality", { minChars: 100 }),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "quality"),
        edge("quality", "pass", "capture"),
        edge("quality", "fail", "skip"),
      ],
    });
    const quality = pipeline.nodes.find((entry) => entry.id === "quality");
    expect(quality?.kind).toBe("quality");
    expect(quality?.kind === "quality" ? quality.minParagraphs : 0).toBe(2);
    expect(quality?.kind === "quality" ? quality.maxLinkDensity : 0).toBe(0.55);

    const clamped = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("quality", "quality", { minChars: 100, minParagraphs: -5, maxLinkDensity: 4 }),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "quality"),
        edge("quality", "pass", "capture"),
        edge("quality", "fail", "skip"),
      ],
    });
    const clampedQuality = clamped.nodes.find((entry) => entry.id === "quality");
    expect(clampedQuality?.kind === "quality" ? clampedQuality.minParagraphs : -1).toBe(0);
    expect(clampedQuality?.kind === "quality" ? clampedQuality.maxLinkDensity : -1).toBe(1);
  });

  it("stores a trimmed decision prompt", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("decision", "decision", { prompt: "  keep docs  " }),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "decision"),
        edge("decision", "keep", "capture"),
        edge("decision", "skip", "skip"),
      ],
    });
    const decision = pipeline.nodes.find((entry) => entry.id === "decision");
    expect(decision?.kind === "decision" ? decision.prompt : undefined).toBe("keep docs");
  });

  it("re-adds the global list matchers to imported graphs", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [node("entry", "entry"), node("capture", "capture")],
      edges: [edge("entry", "out", "capture")],
    });
    expect(pipeline.nodes.find((entry) => entry.id === "blocklist")?.kind).toBe("url");
    expect(pipeline.nodes.find((entry) => entry.id === "allowlist")?.kind).toBe("url");
  });

  it("renames the legacy Recapture window label to Visit bucket", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("seen", "seen", { label: "Recapture window" }),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "seen"),
        edge("seen", "pass", "capture"),
        edge("seen", "fail", "skip"),
      ],
    });
    expect(pipeline.nodes.find((entry) => entry.kind === "seen")?.label).toBe("Visit bucket");
  });

  it("keeps a repaired graph's visit bucket between the global lists", () => {
    const pipeline = parsePipeline({
      version: 1,
      nodes: [
        node("entry", "entry"),
        node("seen", "seen"),
        node("capture", "capture"),
        node("skip", "skip"),
      ],
      edges: [
        edge("entry", "out", "seen"),
        edge("seen", "pass", "capture"),
        edge("seen", "fail", "skip"),
      ],
    });
    expect(
      pipeline.edges.find((entry) => entry.source === "entry" && entry.sourceHandle === "out")
        ?.target,
    ).toBe("blocklist");
    expect(
      pipeline.edges.find((entry) => entry.source === "blocklist" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("seen");
    expect(
      pipeline.edges.find((entry) => entry.source === "seen" && entry.sourceHandle === "pass")
        ?.target,
    ).toBe("allowlist");
    expect(
      pipeline.edges.find((entry) => entry.source === "allowlist" && entry.sourceHandle === "else")
        ?.target,
    ).toBe("capture");
    expect(
      pipeline.edges.find((entry) => entry.source === "allowlist" && entry.sourceHandle === "match")
        ?.target,
    ).toBe("capture");
  });
});
