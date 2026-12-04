import type { Health } from "./types";

export const TOKEN_KEY = "mem2.token";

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

function storage(): Storage | null {
  return typeof localStorage === "undefined" ? null : localStorage;
}

export function getToken(): string {
  return (storage()?.getItem(TOKEN_KEY) ?? "").trim();
}

export function setToken(token: string): void {
  const value = token.trim();
  if (value) storage()?.setItem(TOKEN_KEY, value);
  else storage()?.removeItem(TOKEN_KEY);
}

export function forgetToken(): void {
  storage()?.removeItem(TOKEN_KEY);
}

/** JSON request init for the common `POST`/`PUT` shape. */
export function jsonInit(method: string, body: unknown): RequestInit {
  return {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  };
}

/**
 * One place that turns a failed API call into a readable error: the API answers
 * `{error, message}` and a bare status code tells the user nothing.
 */
export async function api<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  headers.set("Accept", "application/json");
  const token = getToken();
  if (token) headers.set("Authorization", `Bearer ${token}`);

  const response = await fetch(path, { ...init, headers });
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

export function errorText(error: unknown): string {
  if (error instanceof Error) return error.message;
  return String(error);
}

/** A readable line for a failed task, including timeouts and aborts. */
export function failureText(failure: {
  reason: "timeout" | "aborted" | "error";
  error?: unknown;
}): string {
  if (failure.reason === "timeout") return "The request timed out.";
  if (failure.reason === "aborted") return "The request was cancelled.";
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
