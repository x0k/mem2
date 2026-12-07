// Shared types for mem2 Capture.
//
// The page-side extractors are serialised by `chrome.scripting.executeScript`,
// so they must not import runtime values from these modules.

export type CaptureMode = "page" | "selection";
export type SiteAction = "allow" | "block";
export type CaptureDecision = "keep" | "skip" | "unsure";

/** A full URLPattern string or a URLPattern input object. */
export type UrlPatternInput = string | URLPatternInit;
export type UrlTest = (url: string) => boolean;

/**
 * A node in the capture pipeline. The graph is executed from the single
 * `entry` node until a terminal (`capture` or `skip`) is reached.
 *
 * Conditional nodes expose named source handles. Edges are followed by handle,
 * so one node can branch into several paths:
 *
 *   url, registry, youtube, seen, min-chars, quality -> pass | fail
 *   switch                                           -> case-<id> | default
 *   decision                                         -> keep | skip | unsure
 */
export type PipelineNodeKind =
  | "entry"
  | "url"
  | "switch"
  | "registry"
  | "youtube"
  | "seen"
  | "min-chars"
  | "quality"
  | "decision"
  | "capture"
  | "skip";

/** One ordered case on a `switch` node. The first matching case wins. */
export interface SwitchCase {
  id: string;
  label?: string;
  patterns: string[];
}

export interface PipelineNode {
  id: string;
  kind: PipelineNodeKind;
  position: { x: number; y: number };
  label?: string;
  /** `url`: whether a match passes (`allow`) or fails (`block`) the node. */
  action?: "allow" | "block";
  /** `url` patterns. Full URLPattern strings, one per entry. */
  patterns?: string[];
  /** `switch`: ordered site routes. Empty patterns never match. */
  cases?: SwitchCase[];
  /** `registry`: patterns that override a registry match. */
  allowPatterns?: string[];
  /** `min-chars` and `quality`: character threshold. 0 disables it. */
  minChars?: number;
  /** `skip`: why this terminal stopped the capture. */
  reason?: string;
}

export interface PipelineEdge {
  id: string;
  source: string;
  target: string;
  sourceHandle?: string;
}

export interface Pipeline {
  version: 1;
  nodes: PipelineNode[];
  edges: PipelineEdge[];
}

export interface Settings {
  serverUrl: string;
  apiKey: string;
  autoCapture: boolean;
  delaySeconds: number;
  recaptureMinutes: number;
  pipeline: Pipeline;
}

export interface AuthBlock {
  fingerprint: string;
  message: string;
  at: number;
}

export interface SkipEntry {
  at: number;
  reason: string;
}

export interface QualityInfo {
  root: string;
  chars?: number;
  linkDensity: number;
  paragraphs: number;
  password?: boolean;
}

export interface QualityVerdict {
  ok: boolean;
  reason: string;
  chars: number;
  root: string;
  density: number;
  paragraphs: number;
}

export interface YouTubeMeta {
  videoId: string;
  language: string;
  automatic: boolean;
  transcript: boolean;
  segments: number;
  error: string;
}

export interface PageDocument {
  adapter: string;
  trusted: boolean;
  title: string;
  url: string;
  canonicalUrl: string;
  sourceType: string;
  text: string;
  quality: QualityInfo;
  youtube?: YouTubeMeta | null;
  warnings: string[];
}

export interface SelectionDocument {
  title: string;
  url: string;
  text: string;
}

export interface CapturePayload {
  body: string;
  title?: string;
  url?: string;
  source_type: string;
}

export interface CaptureResult {
  status: string;
  chunk_count: number;
  [key: string]: unknown;
}

export interface LastCapture {
  mode: "auto" | "manual" | "retry" | "highlights";
  title?: string;
  url?: string;
  status?: string;
  chunks?: number;
  queued?: boolean;
  truncated?: boolean;
  error?: string;
  at?: number;
}

export interface QueueItem {
  id: string;
  key: string;
  payload: CapturePayload;
  mode: string;
  title: string;
  url: string;
  sourceUrl: string;
  createdAt: number;
  attempts: number;
  nextAt: number;
  lastError: string;
}

export interface QueueInfo {
  count: number;
  nextAt: number | null;
  authBlocked: boolean;
  authError: string;
}

export interface Registry {
  id: string;
  name: string;
  patterns: UrlPatternInput[];
  addedAt: number;
}

export interface CompiledRegistry extends Registry {
  tests: UrlTest[];
}

export interface PolicyVerdict {
  action: "auto" | "manual";
  registry: string;
}

export interface Verdict {
  allowed: boolean;
  reason: string;
  policy?: PolicyVerdict;
}

export interface Decision {
  decision: CaptureDecision;
  degraded: boolean;
}

export interface SiteRule {
  host: string;
  blockedBy: string | null;
  allowedBy: string | null;
}

export interface SiteRuleResult {
  host: string;
  action: SiteAction;
  verdict: Verdict;
  policy: PolicyVerdict;
  rule: SiteRule;
}

export interface Preview {
  configured: boolean;
  hasPermission: boolean;
  apiKeySet: boolean;
  autoCapture: boolean;
  serverUrl: string;
  title: string;
  url: string;
  chars: number;
  bytes: number;
  truncated: boolean;
  preview: string;
  selectionChars: number;
  auto: Verdict;
  policy: PolicyVerdict;
  quality: QualityVerdict;
  rule: SiteRule;
  seen: boolean;
  skip: SkipEntry | null;
  queue: QueueInfo;
  youtube: YouTubeMeta | null;
  last: LastCapture | null;
}

export interface StatusResponse extends QueueInfo {
  serverUrl: string;
  configured: boolean;
  hasPermission: boolean;
  apiKeySet: boolean;
  autoCapture: boolean;
  last: LastCapture | null;
}

export interface QueueDrainResponse extends QueueInfo {
  drained: number;
  dropped: number;
}

export interface CaptureMessageResponse {
  result: CaptureResult & {
    queued: boolean;
    truncated: boolean;
    mode: CaptureMode;
    title: string;
    url: string;
    sourceUrl: string;
    youtube: YouTubeMeta | null;
  };
}

export interface PreviewMessageResponse {
  preview: Preview;
}

export interface HighlightResponse {
  active: boolean;
}

export interface SaveHighlightsResponse {
  queued: boolean;
  count: number;
  truncated: boolean;
  status: string;
}

export type Message =
  | { type: "status" }
  | { type: "preview"; tabId: number }
  | { type: "capture"; tabId: number; mode: CaptureMode }
  | { type: "queue-status" }
  | { type: "queue-wake" }
  | { type: "queue-drain" }
  | { type: "site-rule"; tabId: number; action: SiteAction }
  | { type: "highlight"; tabId: number }
  | {
      type: "save-highlights";
      title: string;
      url: string;
      highlights: string[];
    };

export interface ResponseMap {
  status: StatusResponse;
  preview: PreviewMessageResponse;
  capture: CaptureMessageResponse;
  "queue-status": QueueInfo;
  "queue-wake": QueueInfo;
  "queue-drain": QueueDrainResponse;
  "site-rule": SiteRuleResult;
  highlight: HighlightResponse;
  "save-highlights": SaveHighlightsResponse;
}

export type MessageOf<K extends keyof ResponseMap> = Extract<
  Message,
  { type: K }
>;
