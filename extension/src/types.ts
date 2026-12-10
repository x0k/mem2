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
 *   url                    -> match | else
 *   seen, quality          -> pass | fail
 *   decision               -> keep | skip | unsure
 *
 * `url` is the URL matcher. It matches its own patterns. The Global blocklist
 * matcher also matches every pattern in the uploaded site lists; the wiring
 * decides whether a match captures or skips, so there is no block/allow flag on
 * the node.
 *
 * The two global lists are pre-wired `url` nodes with the fixed ids `blocklist`
 * and `allowlist`. The default graph sends blocklist matches through the
 * allowlist so an explicit allow wins; both are protected from deletion by the
 * editor, but they are otherwise ordinary matchers.
 */
export type PipelineNodeKind = PipelineNode["kind"];

interface PipelineNodeBase {
  id: string;
  position: { x: number; y: number };
  label?: string;
}

export interface EntryNode extends PipelineNodeBase {
  kind: "entry";
}

export interface UrlNode extends PipelineNodeBase {
  kind: "url";
  /** URLPattern strings, one per entry. */
  patterns: string[];
}

export interface SeenNode extends PipelineNodeBase {
  kind: "seen";
}

export interface QualityNode extends PipelineNodeBase {
  kind: "quality";
  /** Character threshold. 0 disables it. */
  minChars: number;
  /** Paragraph floor for article-like content. 0 disables it. */
  minParagraphs: number;
  /** Link density above which a body-rooted page counts as a feed. 0..1; 1 disables it. */
  maxLinkDensity: number;
}

export interface DecisionNode extends PipelineNodeBase {
  kind: "decision";
  /** Extra guidance sent with the capture question. */
  prompt?: string;
}

export interface CaptureNode extends PipelineNodeBase {
  kind: "capture";
}

export interface SkipNode extends PipelineNodeBase {
  kind: "skip";
  /** Why this terminal stopped the capture. */
  reason?: string;
}

export type PipelineNode =
  | EntryNode
  | UrlNode
  | SeenNode
  | QualityNode
  | DecisionNode
  | CaptureNode
  | SkipNode;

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
  /** Keep the server-side settings backup in sync automatically. Local only. */
  autoSync: boolean;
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
  /// Readability numbers from the extractor, stored server-side for the
  /// retention graph's readability node. Page captures only.
  quality?: {
    root: string;
    chars: number;
    link_density: number;
    paragraphs: number;
  };
  /// Stable client-chosen identity. Page captures use the canonical URL; a
  /// selection omits it so the server content-addresses the body.
  external_id?: string;
  /// `prose` (default) or `verbatim`.
  processing?: "prose" | "verbatim";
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

export type MessageOf<K extends keyof ResponseMap> = Extract<Message, { type: K }>;
