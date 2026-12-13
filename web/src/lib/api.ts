import { m } from "#lib/paraglide/messages.js";

import type { Health } from "./types";

const SESSION_PATH = "/api/internal/session";

interface SessionResponse {
  csrf_token: string;
  expires_at: string;
}

interface ApiErrorBody {
  error?: unknown;
  message?: unknown;
}

export class ApiError extends Error {
  constructor(
    public readonly status: number,
    message: string,
    public readonly code: string | null = null,
    public readonly detail: unknown = null,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

/**
 * The session-bound CSRF token. It lives only in this module's memory: the
 * server keeps a hash of it, so there is no cookie for JavaScript to read and a
 * cross-site form cannot reproduce the `X-Mem2-CSRF` header.
 */
let csrf = "";

function rememberSession(body: unknown): void {
  if (
    body &&
    typeof body === "object" &&
    typeof (body as SessionResponse).csrf_token === "string"
  ) {
    csrf = (body as SessionResponse).csrf_token;
  }
}

/** Builds the shared `ApiError` from an error response's text. */
function apiErrorFromText(status: number, statusText: string, text: string): ApiError {
  let body: unknown = null;
  if (text) {
    try {
      body = JSON.parse(text);
    } catch {
      body = text;
    }
  }
  const problem = (body && typeof body === "object" ? body : {}) as ApiErrorBody;
  const message =
    typeof problem.message === "string"
      ? problem.message
      : typeof body === "string" && body
        ? body
        : statusText || `HTTP ${status}`;
  const code = typeof problem.error === "string" ? problem.error : null;
  return new ApiError(status, message, code, body);
}

/** One fetch plus the shared `{error, message}` decoding. */
async function rawRequest<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  headers.set("Accept", "application/json");
  const response = await fetch(path, { ...init, headers, credentials: "same-origin" });
  const text = await response.text();
  if (!response.ok) {
    throw apiErrorFromText(response.status, response.statusText, text);
  }
  if (!text) return null as T;
  try {
    return JSON.parse(text) as T;
  } catch {
    return text as T;
  }
}

let csrfPromise: Promise<void> | null = null;
let refreshPromise: Promise<void> | null = null;

/** Fetches the session's current CSRF token, serialised across concurrent calls. */
function refreshSession(): Promise<void> {
  refreshPromise ??= rawRequest<SessionResponse>(SESSION_PATH, { method: "GET" })
    .then(rememberSession)
    .finally(() => {
      refreshPromise = null;
    });
  return refreshPromise;
}

/**
 * Makes sure an unsafe request can carry a CSRF token. An existing session is
 * refreshed; in forward-auth mode a missing session is bootstrapped from the
 * trusted proxy identity. Static and OIDC sessions need an explicit login.
 */
function ensureCsrf(): Promise<void> {
  if (csrf) return Promise.resolve();
  csrfPromise ??= (async () => {
    try {
      await refreshSession();
      return;
    } catch (error) {
      if (!(error instanceof ApiError) || error.status !== 401) throw error;
    }
    const health = await rawRequest<Health>("/health");
    if (health.auth_mode !== "forward-auth") {
      throw new ApiError(401, m.api_not_signed_in(), "unauthorized");
    }
    rememberSession(await rawRequest<SessionResponse>(SESSION_PATH, { method: "POST" }));
  })().finally(() => {
    csrfPromise = null;
  });
  return csrfPromise;
}

/**
 * Exchanges a bearer token for an opaque server-side session. API keys are
 * deliberately rejected by the server: they are for clients and the browser
 * extension, not for signing in to the web UI.
 */
export async function createSession(token: string): Promise<void> {
  const value = token.trim();
  if (!value) throw new Error(m.api_enter_bearer_token());
  rememberSession(
    await rawRequest<SessionResponse>(SESSION_PATH, {
      method: "POST",
      headers: { Authorization: `Bearer ${value}` },
    }),
  );
}

/** Deletes the server-side session. Idempotent, so signing out twice is harmless. */
export async function clearSession(): Promise<void> {
  try {
    await rawRequest<void>(SESSION_PATH, { method: "DELETE" });
  } finally {
    csrf = "";
  }
}

const SAFE_METHODS = new Set(["GET", "HEAD", "OPTIONS"]);

function isSessionPath(url: string): boolean {
  try {
    return new URL(url).pathname === SESSION_PATH;
  } catch {
    return false;
  }
}

/**
 * The `fetch` the generated Hey API client runs through (see `./hey-api.ts`).
 * Unsafe session requests carry `X-Mem2-CSRF`; if another tab rotated the
 * token after this page loaded, the server answers 403 — refreshing the
 * session once and retrying makes concurrent tabs work without weakening the
 * check. HTTP failures are thrown as `ApiError` here, so generated-client
 * callers (with `throwOnError`) reject with the same error type the rest of
 * the UI already catches (`isUnauthorized`, `failureText`, …). The session
 * bootstrap calls above deliberately stay on `rawRequest`: they are what
 * make a token available in the first place.
 */
export async function mem2Fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const request = new Request(input, init);
  if (isSessionPath(request.url)) {
    return fetch(request);
  }
  const method = request.method.toUpperCase();
  const safe = SAFE_METHODS.has(method);
  const bearer = request.headers.has("Authorization");
  const headers = new Headers(request.headers);
  if (!headers.has("Accept")) headers.set("Accept", "application/json");
  if (!safe && !bearer) {
    await ensureCsrf();
    if (csrf) headers.set("X-Mem2-CSRF", csrf);
  }
  // Clone before the first attempt consumes the body, so a rotated-token
  // retry can replay the identical request once.
  const retryClone = safe || bearer ? null : request.clone();
  const response = await fetch(new Request(request, { headers, credentials: "same-origin" }));
  if (response.ok) return response;

  const text = await response.text();
  const error = apiErrorFromText(response.status, response.statusText, text);
  const rotated =
    !safe &&
    !bearer &&
    retryClone !== null &&
    error.status === 403 &&
    error.message.includes("X-Mem2-CSRF");
  if (!rotated) throw error;

  await refreshSession();
  const retryHeaders = new Headers(retryClone.headers);
  if (!retryHeaders.has("Accept")) retryHeaders.set("Accept", "application/json");
  if (csrf) retryHeaders.set("X-Mem2-CSRF", csrf);
  const retryResponse = await fetch(
    new Request(retryClone, { headers: retryHeaders, credentials: "same-origin" }),
  );
  if (!retryResponse.ok) {
    throw apiErrorFromText(
      retryResponse.status,
      retryResponse.statusText,
      await retryResponse.text(),
    );
  }
  return retryResponse;
}

export function errorText(error: unknown): string {
  if (error instanceof Error) return error.message;
  return String(error);
}

/** A readable line for a failed task, including timeouts and aborts. */
export function failureText(failure: {
  reason: "timeout" | "aborted" | "error";
  error?: unknown;
}): string {
  if (failure.reason === "timeout") return m.api_request_timed_out();
  if (failure.reason === "aborted") return m.api_request_cancelled();
  return errorText(failure.error);
}

export function isUnauthorized(error: unknown): boolean {
  return error instanceof ApiError && error.status === 401;
}
