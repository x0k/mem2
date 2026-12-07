// The toolbar icon is a status light: it says whether this page will be
// captured automatically, was captured, is queued, or needs attention.
//
// Chrome keeps an action state per tab. The worker computes a status from the
// current settings and URL, then swaps the icon, badge and tooltip together so
// the three cannot disagree. The icons are the docs favicon with a coloured dot
// in the bottom-right corner; `base` has no dot and means "not capturing".

import type { Verdict } from "./types";

export type ActionStatus =
  | "off"
  | "ready"
  | "skip"
  | "queued"
  | "captured"
  | "error";

export interface ActionState {
  status: ActionStatus;
  /** The toolbar tooltip, prefixed with the extension name. */
  title: string;
  /** A short badge, or an empty string to leave the icon unbadged. */
  badge: string;
  badgeColor: string;
}

const ICON_SIZES = [16, 32, 48, 128] as const;

// `captured` reuses the green dot: the check badge distinguishes it from a page
// that merely qualifies. `off` is the undotted favicon.
const ICON_VARIANT: Record<ActionStatus, string> = {
  off: "base",
  ready: "ready",
  skip: "skip",
  queued: "queued",
  captured: "ready",
  error: "error",
};

const GREEN = "#22c55e";
const GRAY = "#6b7280";
const AMBER = "#f59e0b";
const RED = "#ef4444";

// `__MEM2_DEV__` is replaced at build time. Tests and normal builds leave it
// undefined, so the release name is used.
const NAME =
  typeof __MEM2_DEV__ !== "undefined" && __MEM2_DEV__
    ? "[dev] mem2 Capture"
    : "mem2 Capture";

/** The icon paths for one status, in every size Chrome may ask for. */
export function actionIcon(status: ActionStatus): Record<string, string> {
  const variant = ICON_VARIANT[status];
  return Object.fromEntries(
    ICON_SIZES.map((size) => [String(size), `icons/${variant}-${size}.png`]),
  );
}

function title(detail: string): string {
  const text = detail.trim().replace(/\.+$/, "");
  return text ? `${NAME} — ${text}.` : NAME;
}

function state(
  status: ActionStatus,
  detail: string,
  badge: string,
  badgeColor: string,
): ActionState {
  return { status, title: title(detail), badge, badgeColor };
}

/** Automatic capture cannot run: no server, no key, no permission or turned off. */
export function offStatus(detail: string): ActionState {
  return state("off", detail, "", GRAY);
}

/** The page passed the local rules and will be captured when it finishes loading. */
export function readyStatus(
  detail = "this page qualifies for automatic capture",
): ActionState {
  return state("ready", detail, "", GREEN);
}

/** A local rule or the page itself said not to capture. */
export function skippedStatus(reason: string): ActionState {
  return state(
    "skip",
    `this page will not be captured automatically: ${reason}`,
    "–",
    GRAY,
  );
}

/** The capture is in the outbox and will be retried when the server is reachable. */
export function queuedStatus(
  detail = "saved to the outbox; waiting to sync",
): ActionState {
  return state("queued", detail, "…", AMBER);
}

/** The page was sent to mem2. */
export function capturedStatus(detail = "captured"): ActionState {
  return state("captured", detail, "✓", GREEN);
}

/** The last attempt failed, or the credential was rejected. */
export function errorStatus(detail: string): ActionState {
  return state("error", detail, "!", RED);
}

export interface PageStatusInput {
  configured: boolean;
  hasPermission: boolean;
  apiKeySet: boolean;
  autoCapture: boolean;
  /** The server's rejection message, or null when the key is not blocked. */
  authError: string | null;
  /** False for chrome://, file:// and other pages the extension cannot read. */
  supported: boolean;
  /** The URL-only pipeline result, or null when it was not computed. */
  verdict: Verdict | null;
}

/**
 * Maps the settings and a URL-only verdict to the toolbar state. The popup adds
 * the page-dependent gates; this is the status that can be known without reading
 * the page, which is what the worker uses on tab activation.
 */
export function pageStatus(input: PageStatusInput): ActionState {
  if (!input.configured) {
    return offStatus("set the mem2 server URL in Settings");
  }
  if (!input.hasPermission) {
    return offStatus("the extension has no access to web pages");
  }
  if (input.authError) {
    return errorStatus(input.authError);
  }
  if (!input.apiKeySet) {
    return offStatus("no API key set; add one in Settings");
  }
  if (!input.supported) {
    return offStatus("only http(s) pages can be captured");
  }
  if (!input.autoCapture) {
    return offStatus("automatic capture is off");
  }
  if (input.verdict && input.verdict.allowed) {
    return readyStatus();
  }
  return skippedStatus(
    input.verdict?.reason || "not eligible for automatic capture",
  );
}
