// Capture pipeline execution and site-rule helpers.
//
// The graph is deliberately small and deterministic. Nodes that only need the
// URL run before the page is read, so a blocked page is never extracted. A node
// that needs the page calls the supplied `loadPage` callback once; the worker
// only reads a page once a URL-only node allows it, while the editor is free to
// put filters in any order.

import { policyFor } from "./policy";
import { assessQuality } from "./quality";
import { isPrivateHost, matchingPattern, parseUrl, seenRecently } from "./settings";
import type {
  CaptureDecision,
  CompiledRegistry,
  Decision,
  PageDocument,
  Pipeline,
  PipelineEdge,
  PipelineNode,
  PolicyVerdict,
  Settings,
  SiteAction,
} from "./types";
import { canonicalWatchUrl, isYouTubeUrl, youtubeVideoId } from "./youtube";

export interface PipelinePage {
  page: PageDocument;
  text: string;
}

export interface PipelineContext {
  settings: Settings;
  url: string;
  registries: CompiledRegistry[];
  /** Present when the caller already extracted the page (popup preview). */
  page?: PageDocument;
  text?: string;
  /** Lazily extracts the page when the graph reaches a page-dependent node. */
  loadPage?: () => Promise<PipelinePage | null>;
  /** Injected in the worker; previews treat the decision node as "keep". */
  decide?: (page: PageDocument, text: string) => Promise<Decision>;
}

export interface PipelineStep {
  nodeId: string;
  kind: PipelineNode["kind"];
  outcome: string;
  reason: string;
}

export interface PipelineOutcome {
  action: "capture" | "skip";
  reason: string;
  policy?: PolicyVerdict;
  /** A recapture-window skip is expected and should not be recorded as a skip. */
  silent?: boolean;
  /** The graph reached a page-dependent node and no page was loaded. */
  pendingPage?: boolean;
  steps: PipelineStep[];
}

interface NodeOutcome {
  handle?: string;
  action?: "capture" | "skip";
  reason?: string;
  silent?: boolean;
  pendingPage?: boolean;
  policy?: PolicyVerdict;
}

function edgeFor(pipeline: Pipeline, source: string, handle: string): PipelineEdge | undefined {
  return pipeline.edges.find(
    (edge) => edge.source === source && (edge.sourceHandle || "") === handle,
  );
}

function patternMatch(patterns: string[] | undefined, url: string): string | null {
  return matchingPattern(patterns || [], url);
}

async function ensurePage(context: PipelineContext): Promise<PipelinePage | null> {
  if (context.page && context.text !== undefined) {
    return { page: context.page, text: context.text };
  }
  if (!context.loadPage) return null;
  const loaded = await context.loadPage();
  if (!loaded) return null;
  context.page = loaded.page;
  context.text = loaded.text;
  return loaded;
}

function reasonForDecision(decision: CaptureDecision): string {
  if (decision === "skip") return "the server's decision model skipped it";
  if (decision === "unsure") return "the decision model was unsure";
  return "";
}

async function evaluateNode(node: PipelineNode, context: PipelineContext): Promise<NodeOutcome> {
  switch (node.kind) {
    case "entry":
      return { handle: "out" };
    case "url": {
      const matched = patternMatch(node.patterns, context.url);
      if (node.action === "allow") {
        if (!node.patterns || !node.patterns.length) {
          return { handle: "fail", reason: "the allowlist is empty" };
        }
        return matched ? { handle: "pass" } : { handle: "fail", reason: "not on the allowlist" };
      }
      return matched ? { handle: "fail", reason: `blocked by ${matched}` } : { handle: "pass" };
    }
    case "switch": {
      for (const entry of node.cases || []) {
        const matched = patternMatch(entry.patterns, context.url);
        if (matched) {
          return {
            handle: `case-${entry.id}`,
            reason: `matched the “${entry.label || entry.id}” route`,
          };
        }
      }
      return { handle: "default" };
    }
    case "registry": {
      const policy = policyFor(context.url, context.registries);
      if (policy.action !== "manual") return { handle: "pass", policy };
      const overridden = patternMatch(node.allowPatterns, context.url);
      if (overridden) return { handle: "pass", policy };
      return {
        handle: "fail",
        reason: `skipped by the “${policy.registry}” site list — capture manually if needed`,
        policy,
      };
    }
    case "youtube":
      // Pass only real video pages. Everything else continues down the fail
      // branch, so a site switch is not needed to route other sites around it.
      // YouTube's own feed/search/channel pages are expected noise and stay
      // out of the skip log; other sites are ordinary pages, not silent skips.
      if (youtubeVideoId(context.url)) return { handle: "pass" };
      return {
        handle: "fail",
        reason: "not a YouTube video page",
        silent: isYouTubeUrl(context.url),
      };
    case "seen": {
      const videoId = youtubeVideoId(context.url);
      const canonical = videoId ? canonicalWatchUrl(videoId) : "";
      if (
        (await seenRecently(context.url, context.settings.recaptureMinutes)) ||
        (canonical && (await seenRecently(canonical, context.settings.recaptureMinutes)))
      ) {
        return {
          handle: "fail",
          reason: "already captured in the current recapture window",
          silent: true,
        };
      }
      return { handle: "pass" };
    }
    case "min-chars": {
      const loaded = await ensurePage(context);
      if (!loaded) {
        if (context.loadPage) {
          return {
            handle: "fail",
            reason: "the page navigated away before it could be read",
            silent: true,
          };
        }
        // A URL-only preview cannot inspect the page. Treat this as a pass so
        // later URL rules still get a chance to reject the page.
        return { handle: "pass", pendingPage: true };
      }
      const chars = loaded.text.length;
      const min = node.minChars || 0;
      return min > 0 && chars < min
        ? {
            handle: "fail",
            reason: `short page (${chars} < ${min} characters)`,
          }
        : { handle: "pass" };
    }
    case "quality": {
      const loaded = await ensurePage(context);
      if (!loaded) {
        if (context.loadPage) {
          return {
            handle: "fail",
            reason: "the page navigated away before it could be read",
            silent: true,
          };
        }
        return { handle: "pass", pendingPage: true };
      }
      const quality = assessQuality({ minChars: node.minChars || 0 }, loaded.page, loaded.text);
      return quality.ok ? { handle: "pass" } : { handle: "fail", reason: quality.reason };
    }
    case "decision": {
      const loaded = await ensurePage(context);
      if (!loaded) {
        if (context.loadPage) {
          return {
            handle: "skip",
            reason: "the page navigated away before it could be read",
            silent: true,
          };
        }
        return { handle: "keep", pendingPage: true };
      }
      const decision = context.decide
        ? await context.decide(loaded.page, loaded.text)
        : { decision: "keep" as const, degraded: true };
      return {
        handle: decision.decision,
        reason: reasonForDecision(decision.decision),
      };
    }
    case "capture":
      return { action: "capture" };
    case "skip":
      return {
        action: "skip",
        reason: node.reason || "the pipeline skipped this page",
      };
  }
}

/**
 * Runs one path through the graph. A conditional node follows the edge for its
 * outcome; a missing edge is a skip with the node's reason, except an unconnected
 * decision `unsure` output, which keeps the page (fail-open).
 */
export async function runPipeline(
  pipeline: Pipeline,
  context: PipelineContext,
): Promise<PipelineOutcome> {
  const steps: PipelineStep[] = [];

  // These guards are not configurable: local/private addresses and the mem2
  // server itself are never captured automatically, even if the graph would
  // allow them. Manual capture still works.
  const url = parseUrl(context.url);
  if (!url) {
    return { action: "skip", reason: "not an http(s) page", steps };
  }
  if (isPrivateHost(url.hostname)) {
    return { action: "skip", reason: "local or private address", steps };
  }
  const server = parseUrl(context.settings.serverUrl);
  if (server && url.origin === server.origin) {
    return { action: "skip", reason: "the mem2 server itself", steps };
  }

  const nodes = new Map(pipeline.nodes.map((node) => [node.id, node]));
  const entry = pipeline.nodes.find((node) => node.kind === "entry");
  if (!entry) {
    return {
      action: "skip",
      reason: "the pipeline has no entry node",
      steps,
    };
  }

  let current: PipelineNode | undefined = entry;
  let policy: PolicyVerdict | undefined;
  let pendingPage = false;
  let silent = false;
  const visited = new Set<string>();

  for (let step = 0; step < 256; step += 1) {
    if (!current) {
      return {
        action: "skip",
        reason: "the pipeline stopped before a terminal node",
        policy,
        steps,
      };
    }
    if (visited.has(current.id)) {
      return {
        action: "skip",
        reason: `the pipeline looped at ${current.label || current.id}`,
        policy,
        steps,
      };
    }
    visited.add(current.id);

    const outcome = await evaluateNode(current, context);
    if (outcome.policy) policy = outcome.policy;
    if (outcome.pendingPage) pendingPage = true;
    if (outcome.silent) silent = true;
    steps.push({
      nodeId: current.id,
      kind: current.kind,
      outcome: outcome.action || outcome.handle || "",
      reason: outcome.reason || "",
    });
    if (outcome.action) {
      let reason = outcome.reason || "";
      if (outcome.action === "skip" && current.kind === "skip" && !current.reason) {
        // The default Skip terminal has no message of its own; keep the reason
        // from the filter that sent the page here so the popup stays useful.
        const previous = [...steps].reverse().find((step) => step.reason && step.kind !== "skip");
        reason = previous?.reason || "the pipeline skipped this page";
      }
      return {
        action: outcome.action,
        reason,
        policy,
        silent: outcome.silent || silent,
        pendingPage: outcome.pendingPage || pendingPage,
        steps,
      };
    }

    const handle = outcome.handle || "";
    let edge = edgeFor(pipeline, current.id, handle);
    if (!edge && current.kind === "decision" && handle === "unsure") {
      // An unsure decision is not a reason to drop the page.
      edge = edgeFor(pipeline, current.id, "keep");
    }
    if (!edge) {
      return {
        action: "skip",
        reason:
          outcome.reason ||
          `the pipeline has no "${handle}" edge after ${current.label || current.id}`,
        policy,
        silent: outcome.silent || silent,
        pendingPage,
        steps,
      };
    }
    current = nodes.get(edge.target);
  }

  return {
    action: "skip",
    reason: "the pipeline exceeded the step limit",
    policy,
    silent,
    pendingPage,
    steps,
  };
}

function withRules(existing: string[] | undefined, rules: string[]): string[] {
  return [...new Set([...(existing || []), ...rules])];
}

function withoutRules(existing: string[] | undefined, rules: string[]): string[] {
  const remove = new Set(rules);
  return (existing || []).filter((pattern) => !remove.has(pattern));
}

function uniqueNodeId(prefix: string, nodes: PipelineNode[]): string {
  const used = new Set(nodes.map((node) => node.id));
  let id = `${prefix}-${crypto.randomUUID().slice(0, 8)}`;
  while (used.has(id)) id = `${prefix}-${crypto.randomUUID().slice(0, 8)}`;
  return id;
}

/**
 * Inserts a pass/fail filter in front of the entry's current path. The default
 * graph ships no empty filter nodes, so quick rules from the popup create the
 * node that stores them: the entry is rewired through it and its fail branch
 * goes to Skip.
 */
function withFilterNode(pipeline: Pipeline, filter: PipelineNode): Pipeline {
  const entry = pipeline.nodes.find((node) => node.kind === "entry");
  if (!entry) return pipeline;

  const nodes = [...pipeline.nodes];
  let edges = [...pipeline.edges];

  let skip = nodes.find((node) => node.kind === "skip");
  if (!skip) {
    skip = {
      id: uniqueNodeId("skip", nodes),
      kind: "skip",
      position: { x: entry.position.x, y: entry.position.y + 220 },
      label: "Skip",
    };
    nodes.push(skip);
  }
  nodes.push(filter);

  const outEdge = edges.find(
    (edge) => edge.source === entry.id && (edge.sourceHandle || "out") === "out",
  );
  const target = outEdge?.target || nodes.find((node) => node.kind === "capture")?.id || skip.id;
  edges = edges.filter((edge) => edge !== outEdge);
  edges.push({
    id: `${entry.id}-out-${filter.id}`,
    source: entry.id,
    target: filter.id,
    sourceHandle: "out",
  });
  edges.push({
    id: `${filter.id}-pass-${target}`,
    source: filter.id,
    target,
    sourceHandle: "pass",
  });
  edges.push({
    id: `${filter.id}-fail-${skip.id}`,
    source: filter.id,
    target: skip.id,
    sourceHandle: "fail",
  });

  return { ...pipeline, nodes, edges };
}

function withBlockNode(pipeline: Pipeline, rules: string[]): Pipeline {
  return withFilterNode(pipeline, {
    id: uniqueNodeId("block", pipeline.nodes),
    kind: "url",
    position: {
      x: pipelineEntry(pipeline).x,
      y: pipelineEntry(pipeline).y - 190,
    },
    label: "Blocklist",
    action: "block",
    patterns: [...rules],
  });
}

function withRegistryNode(pipeline: Pipeline, rules: string[]): Pipeline {
  return withFilterNode(pipeline, {
    id: uniqueNodeId("registry", pipeline.nodes),
    kind: "registry",
    position: {
      x: pipelineEntry(pipeline).x,
      y: pipelineEntry(pipeline).y + 190,
    },
    label: "Site list",
    allowPatterns: [...rules],
  });
}

function pipelineEntry(pipeline: Pipeline): { x: number; y: number } {
  const entry = pipeline.nodes.find((node) => node.kind === "entry");
  return entry ? entry.position : { x: 0, y: 220 };
}

/**
 * Applies a popup quick rule to the graph. A block rule is written to every URL
 * block node and creates one when the graph has none; an allow rule is written
 * to every URL allow node and site-list override list, and removes the host from
 * every blocklist.
 */
export function applySiteRule(
  pipeline: Pipeline,
  action: SiteAction,
  hostRules: string[],
): Pipeline {
  const hasBlockNode = pipeline.nodes.some(
    (node) => node.kind === "url" && node.action === "block",
  );
  const hasRegistryNode = pipeline.nodes.some((node) => node.kind === "registry");
  const nodes = pipeline.nodes.map((node) => {
    if (node.kind === "url") {
      if (action === "block") {
        return {
          ...node,
          patterns:
            node.action === "block"
              ? withRules(node.patterns, hostRules)
              : withoutRules(node.patterns, hostRules),
        };
      }
      return {
        ...node,
        patterns:
          node.action === "allow"
            ? withRules(node.patterns, hostRules)
            : withoutRules(node.patterns, hostRules),
      };
    }
    if (node.kind === "registry") {
      return {
        ...node,
        allowPatterns:
          action === "allow"
            ? withRules(node.allowPatterns, hostRules)
            : withoutRules(node.allowPatterns, hostRules),
      };
    }
    return node;
  });
  const next = { ...pipeline, nodes };
  if (action === "block" && !hasBlockNode) {
    return withBlockNode(next, hostRules);
  }
  if (action === "allow" && !hasRegistryNode) {
    return withRegistryNode(next, hostRules);
  }
  return next;
}

/** The first URL-pattern rule that matches a URL for the given action. */
export function matchingSiteRule(
  pipeline: Pipeline,
  url: string,
  action: SiteAction,
): string | null {
  for (const node of pipeline.nodes) {
    if (node.kind === "url" && node.action === action) {
      const match = patternMatch(node.patterns, url);
      if (match) return match;
    }
    if (action === "allow" && node.kind === "registry") {
      const match = patternMatch(node.allowPatterns, url);
      if (match) return match;
    }
  }
  return null;
}
