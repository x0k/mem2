import { m } from "#lib/paraglide/messages.js";

import type { Health } from "./types";

const SESSION_PATH = "/api/session";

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

let csrfPromise: Promise<void> | null = null;
let refreshPromise: Promise<void> | null = null;

/** Fetches the session's current CSRF token, serialised across concurrent calls. */
function refreshSession(): Promise<void> {
  refreshPromise ??= request<SessionResponse>(SESSION_PATH, { method: "GET" })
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
export function ensureCsrf(): Promise<void> {
  if (csrf) return Promise.resolve();
  csrfPromise ??= (async () => {
    try {
      await refreshSession();
      return;
    } catch (error) {
      if (!(error instanceof ApiError) || error.status !== 401) throw error;
    }
    const health = await loadHealth();
    if (health.auth_mode !== "forward-auth") {
      throw new ApiError(401, m.api_not_signed_in(), "unauthorized");
    }
    rememberSession(await request<SessionResponse>(SESSION_PATH, { method: "POST" }));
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
    await request<SessionResponse>(SESSION_PATH, {
      method: "POST",
      headers: { Authorization: `Bearer ${value}` },
    }),
  );
}

/** Deletes the server-side session. Idempotent, so signing out twice is harmless. */
export async function clearSession(): Promise<void> {
  try {
    await request<void>(SESSION_PATH, { method: "DELETE" });
  } finally {
    csrf = "";
  }
}

/** JSON request init for the common `POST`/`PUT` shape. */
export function jsonInit(method: string, body: unknown): RequestInit {
  return {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  };
}

/** One fetch plus the shared `{error, message}` decoding. */
async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  headers.set("Accept", "application/json");
  const response = await fetch(path, { ...init, headers, credentials: "same-origin" });
  const text = await response.text();
  let body: unknown = null;
  if (text) {
    try {
      body = JSON.parse(text);
    } catch {
      body = text;
    }
  }

  if (!response.ok) {
    const problem = (body && typeof body === "object" ? body : {}) as ApiErrorBody;
    const message =
      typeof problem.message === "string"
        ? problem.message
        : typeof body === "string" && body
          ? body
          : response.statusText || `HTTP ${response.status}`;
    const code = typeof problem.error === "string" ? problem.error : null;
    throw new ApiError(response.status, message, code, body);
  }

  return body as T;
}

/**
 * One place that turns a failed API call into a readable error: the API answers
 * `{error, message}` and a bare status code tells the user nothing.
 *
 * Unsafe session requests carry `X-Mem2-CSRF`. If another tab rotated the token
 * after this page loaded, the server answers 403; refreshing the session once
 * and retrying makes concurrent tabs work without weakening the check.
 */
export async function api<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  headers.set("Accept", "application/json");
  const method = (init.method ?? "GET").toUpperCase();
  const safe = ["GET", "HEAD", "OPTIONS"].includes(method);
  const bearer = headers.has("Authorization");

  if (!safe && !bearer) {
    await ensureCsrf();
    if (csrf) headers.set("X-Mem2-CSRF", csrf);
  }

  try {
    return await request<T>(path, { ...init, headers });
  } catch (error) {
    const rotated =
      error instanceof ApiError && error.status === 403 && error.message.includes("X-Mem2-CSRF");
    if (safe || bearer || !rotated) throw error;
    await refreshSession();
    headers.set("X-Mem2-CSRF", csrf);
    return request<T>(path, { ...init, headers });
  }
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

let healthPromise: Promise<Health> | null = null;

export function loadHealth(force = false): Promise<Health> {
  if (force || !healthPromise) {
    healthPromise = api<Health>("/health").catch((error) => {
      healthPromise = null;
      throw error;
    });
  }
  return healthPromise;
}
