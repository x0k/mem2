// Capture pipeline execution and site-rule helpers.
//
// The graph is deliberately small and deterministic. Nodes that only need the
// URL run before the page is read, so a blocked page is never extracted. A node
// that needs the page calls the supplied `loadPage` callback once; the worker
// only reads a page once a URL-only node allows it, while the editor is free to
// put filters in any order.

import { policyFor } from "./policy";
import { assessQuality } from "./quality";
import {
  GLOBAL_ALLOWLIST_ID,
  GLOBAL_BLOCKLIST_ID,
  ensureGlobalLists,
  isGlobalBlocklist,
  isPrivateHost,
  matchingPattern,
  parseUrl,
  visitBucket,
} from "./settings";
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
import { canonicalWatchUrl, youtubeVideoId } from "./youtube";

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
  decide?: (page: PageDocument, text: string, prompt?: string) => Promise<Decision>;
  /**
   * Refreshes the visit bucket when the seen node runs. The real auto-capture
   * path sets this; previews and URL-only verdicts leave it off.
   */
  trackVisits?: boolean;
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
  /** A same-bucket visit is expected and should not be recorded as a skip. */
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

function patternMatch(patterns: string[], url: string): string | null {
  return matchingPattern(patterns, url);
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
      // A URL matcher checks its own patterns first. The Global blocklist also
      // checks the uploaded site lists, so a matcher used for YouTube does not
      // suddenly route a listed site somewhere else.
      const inline = patternMatch(node.patterns, context.url);
      if (inline) return { handle: "match", reason: `matched ${inline}` };
      if (isGlobalBlocklist(node)) {
        const policy = policyFor(context.url, context.registries);
        if (policy.action === "manual") {
          return {
            handle: "match",
            reason: `matched the “${policy.registry}” site list`,
            policy,
          };
        }
      }
      return { handle: "else", reason: "no URL pattern matched" };
    }
    case "seen": {
      const videoId = youtubeVideoId(context.url);
      const canonical = videoId ? canonicalWatchUrl(videoId) : "";
      const keys = canonical ? [context.url, canonical] : [context.url];
      const bucket = await visitBucket(
        keys,
        context.settings.recaptureMinutes,
        context.trackVisits === true,
      );
      if (bucket === "same") {
        return {
          handle: "fail",
          reason: "already captured in the current visit bucket",
          silent: true,
        };
      }
      return { handle: "pass" };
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
      const quality = assessQuality(
        {
          minChars: node.minChars,
          minParagraphs: node.minParagraphs,
          maxLinkDensity: node.maxLinkDensity,
        },
        loaded.page,
        loaded.text,
      );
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
        ? await context.decide(loaded.page, loaded.text, node.prompt)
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

/**
 * Applies a popup quick rule to the pinned global lists. The host is added to
 * one list and removed from the other; the pinned nodes are created if an
 * imported graph lost them.
 */
function isGlobalList(node: PipelineNode, id: string, label: string): boolean {
  return node.kind === "url" && (node.id === id || node.label === label);
}

export function applySiteRule(
  pipeline: Pipeline,
  action: SiteAction,
  hostRules: string[],
): Pipeline {
  const graph = ensureGlobalLists(pipeline);
  const targetId = action === "block" ? GLOBAL_BLOCKLIST_ID : GLOBAL_ALLOWLIST_ID;
  const targetLabel = action === "block" ? "Global blocklist" : "Global allowlist";
  const oppositeId = action === "block" ? GLOBAL_ALLOWLIST_ID : GLOBAL_BLOCKLIST_ID;
  const oppositeLabel = action === "block" ? "Global allowlist" : "Global blocklist";
  const remove = new Set(hostRules);
  const nodes = graph.nodes.map((node) => {
    if (node.kind !== "url") return node;
    const target = isGlobalList(node, targetId, targetLabel);
    if (!target && !isGlobalList(node, oppositeId, oppositeLabel)) return node;
    const next = target
      ? [...new Set([...node.patterns, ...hostRules])]
      : node.patterns.filter((pattern) => !remove.has(pattern));
    return { ...node, patterns: next };
  });
  return { ...graph, nodes };
}

/** The first global pattern that matches a URL for the given action. */
export function matchingSiteRule(
  pipeline: Pipeline,
  url: string,
  action: SiteAction,
): string | null {
  const id = action === "block" ? GLOBAL_BLOCKLIST_ID : GLOBAL_ALLOWLIST_ID;
  const label = action === "block" ? "Global blocklist" : "Global allowlist";
  const node = pipeline.nodes.find((entry) => isGlobalList(entry, id, label));
  return node && node.kind === "url" ? patternMatch(node.patterns, url) : null;
}
