/**
 * Node-side unit tests for the session transport in `./api`.
 *
 * `fetch` is stubbed with real `Response` objects; nothing else about the
 * environment is faked (the module only touches `fetch`). `Api` keeps state in
 * module scope — the session CSRF token and the in-flight refresh/bootstrap
 * promises — so every test re-imports the module through `vi.resetModules()`
 * to start from a signed-out page.
 */
import { afterEach, describe, expect, it, vi } from "vitest";

import { m } from "#lib/paraglide/messages.js";

import type { ApiError } from "./api";

/**
 * What the module throws on an HTTP failure. Every test imports the class
 * itself (it is a fresh module instance), so only its instance shape is needed
 * for the field assertions.
 */
type ApiErrorShape = InstanceType<typeof ApiError>;

const SESSION_PATH = "/api/internal/session";
const ORIGIN = "https://mem2.example.org";

// `loadApi` stubs `fetch` for the whole worker; put the real one back between files.
afterEach(() => vi.unstubAllGlobals());

interface Call {
  url: string;
  /** The request path: `rawRequest` fetches root-relative paths, `mem2Fetch` builds absolute `Request`s. */
  path: string;
  method: string;
  headers: Headers;
  credentials: string;
  body: string | null;
}

let calls: Call[] = [];
let responder: (call: Call) => Response;

async function bodyText(input: Request): Promise<string | null> {
  if (input.bodyUsed) return null;
  try {
    // Cloning tees the stream, so the request `mem2Fetch` is sending stays usable.
    return await input.clone().text();
  } catch {
    return null;
  }
}

async function record(input: RequestInfo | URL, init?: RequestInit): Promise<Call> {
  const requestLike = input instanceof Request;
  const url = requestLike ? input.url : String(input);
  const headers = new Headers(requestLike ? input.headers : init?.headers);
  const body = requestLike
    ? await bodyText(input)
    : typeof init?.body === "string"
      ? init.body
      : init?.body instanceof URLSearchParams
        ? init.body.toString()
        : null;
  return {
    url,
    path: pathname(url),
    method: requestLike ? input.method : (init?.method ?? "GET"),
    headers,
    credentials: requestLike ? input.credentials : (init?.credentials ?? "same-origin"),
    body,
  };
}

/** `rawRequest` fetches root-relative paths; `mem2Fetch` builds absolute `Request`s. */
function pathname(url: string): string {
  try {
    return new URL(url).pathname;
  } catch {
    return url;
  }
}

async function loadApi() {
  vi.resetModules();
  calls = [];
  responder = () => new Response(null, { status: 204 });
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    const call = await record(input, init);
    calls.push(call);
    return responder(call);
  });
  return import("./api");
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function sessionResponse(csrfToken = "csrf-1", status = 200): Response {
  return json({ csrf_token: csrfToken, expires_at: "2026-01-01T00:00:00Z" }, status);
}

/** Answers the CSRF bootstrap (a live session) and then any API call. */
function liveSession(csrfToken = "csrf-1"): void {
  responder = (call) =>
    call.path === SESSION_PATH && call.method === "GET"
      ? sessionResponse(csrfToken)
      : json({ ok: true });
}

/** Records every call and answers any of them with a fixed response. */
function always(response: Response): void {
  responder = () => response;
}

/** The `X-Mem2-CSRF` values sent to `method path`, in call order. */
function headerValues(method: string, path: string): (string | null)[] {
  return calls
    .filter((call) => call.method === method && call.path === path)
    .map((call) => call.headers.get("X-Mem2-CSRF"));
}

/** `METHOD /path` for every recorded call, in order. */
function requests(): string[] {
  return calls.map((call) => `${call.method} ${call.path}`);
}

describe("ApiError", () => {
  it("carries the status, message, code and detail", async () => {
    const { ApiError } = await loadApi();
    const error = new ApiError(409, "Memory already exists", "conflict", { id: 7 });
    expect(error).toBeInstanceOf(Error);
    expect(error.name).toBe("ApiError");
    expect(error.status).toBe(409);
    expect(error.message).toBe("Memory already exists");
    expect(error.code).toBe("conflict");
    expect(error.detail).toEqual({ id: 7 });
  });

  it("defaults the code and detail to null", async () => {
    const { ApiError } = await loadApi();
    const error = new ApiError(500, "Boom");
    expect(error.code).toBeNull();
    expect(error.detail).toBeNull();
  });
});

describe("createSession", () => {
  it("posts the bearer token to the session route", async () => {
    const { createSession } = await loadApi();
    responder = () => sessionResponse("csrf-from-token");

    await expect(createSession(" secret-token ")).resolves.toBeUndefined();

    expect(calls).toHaveLength(1);
    const [call] = calls;
    expect(call.path).toBe(SESSION_PATH);
    expect(call.method).toBe("POST");
    expect(call.headers.get("Authorization")).toBe("Bearer secret-token");
    expect(call.headers.get("Accept")).toBe("application/json");
    expect(call.headers.has("X-Mem2-CSRF")).toBe(false);
    expect(call.credentials).toBe("same-origin");
    expect(call.body).toBeNull();
  });

  it("rejects a blank token without calling the server", async () => {
    const { createSession } = await loadApi();
    await expect(createSession("   ")).rejects.toThrow(m.api_enter_bearer_token());
    expect(calls).toHaveLength(0);
  });

  it("throws the server's answer as an ApiError", async () => {
    const { ApiError, createSession, isUnauthorized } = await loadApi();
    responder = () => json({ error: "unauthorized", message: "Invalid token" }, 401);

    const error = await createSession("nope").catch((thrown: unknown) => thrown);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(401);
    expect((error as ApiErrorShape).code).toBe("unauthorized");
    expect((error as ApiErrorShape).message).toBe("Invalid token");
    expect(isUnauthorized(error)).toBe(true);
  });

  it("does not cache a CSRF token from a failed sign-in", async () => {
    const { clearSession, createSession, mem2Fetch } = await loadApi();
    responder = (call) => {
      if (call.method === "DELETE") return new Response(null, { status: 204 });
      if (call.path === "/health") return json({ auth_mode: "static" });
      return json({ error: "unauthorized" }, 401);
    };

    await expect(createSession("bad")).rejects.toThrow();
    await expect(mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" })).rejects.toThrow(
      m.api_not_signed_in(),
    );
    // Nothing unsafe went out without a token: the sign-in POST, the bootstrap
    // refresh, the health probe — and no document POST.
    expect(requests()).toEqual([`POST ${SESSION_PATH}`, `GET ${SESSION_PATH}`, "GET /health"]);
    await clearSession();
  });

  it("ignores a session response without a CSRF token and refreshes for one", async () => {
    const { createSession, mem2Fetch } = await loadApi();
    responder = (call) => {
      if (call.method === "POST" && call.path === SESSION_PATH)
        return json({ expires_at: "2026-01-01T00:00:00Z" });
      if (call.method === "GET" && call.path === SESSION_PATH) return sessionResponse("csrf-2");
      return json({ ok: true });
    };

    await createSession("token");
    const response = await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });

    expect(response.ok).toBe(true);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-2"]);
  });
});

describe("clearSession", () => {
  it("deletes the session and drops the CSRF token", async () => {
    const { clearSession, mem2Fetch } = await loadApi();
    liveSession("csrf-1");

    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });
    calls = [];

    await expect(clearSession()).resolves.toBeUndefined();
    expect(calls).toHaveLength(1);
    expect(calls[0].method).toBe("DELETE");
    expect(calls[0].path).toBe(SESSION_PATH);
    expect(calls[0].headers.get("Accept")).toBe("application/json");
    expect(calls[0].headers.has("X-Mem2-CSRF")).toBe(false);
    expect(calls[0].credentials).toBe("same-origin");

    // The token is gone, so the next unsafe request has to bootstrap again.
    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });
    expect(requests()).toEqual([
      `DELETE ${SESSION_PATH}`,
      `GET ${SESSION_PATH}`,
      "POST /api/v1/documents",
    ]);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-1"]);
  });

  it("is idempotent", async () => {
    const { clearSession } = await loadApi();
    always(new Response(null, { status: 204 }));

    await clearSession();
    await expect(clearSession()).resolves.toBeUndefined();
    expect(calls.map((call) => call.method)).toEqual(["DELETE", "DELETE"]);
  });

  it("clears the CSRF token even when the delete fails", async () => {
    const { ApiError, clearSession, mem2Fetch } = await loadApi();
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });

    responder = (call) => {
      if (call.method === "DELETE") return json({ error: "gone" }, 404);
      if (call.path === SESSION_PATH) return sessionResponse("csrf-1");
      return json({ ok: true });
    };

    const error = await clearSession().catch((thrown: unknown) => thrown);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(404);

    calls = [];
    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });
    expect(calls.map((call) => call.method)).toEqual(["GET", "POST"]);
  });
});

describe("mem2Fetch", () => {
  it("refreshes the session and sends the CSRF token on unsafe requests", async () => {
    const { mem2Fetch } = await loadApi();
    liveSession("csrf-1");

    const response = await mem2Fetch(`${ORIGIN}/api/v1/documents`, {
      method: "POST",
      headers: { "Idempotency-Key": "key-1" },
    });

    expect(response.ok).toBe(true);
    expect(await response.json()).toEqual({ ok: true });
    expect(requests()).toEqual([`GET ${SESSION_PATH}`, "POST /api/v1/documents"]);
    const post = calls[1];
    expect(post.headers.get("X-Mem2-CSRF")).toBe("csrf-1");
    expect(post.headers.get("Accept")).toBe("application/json");
    expect(post.headers.get("Idempotency-Key")).toBe("key-1");
    expect(post.credentials).toBe("same-origin");
  });

  it("keeps the token in memory for the next unsafe request", async () => {
    const { mem2Fetch } = await loadApi();
    liveSession("csrf-1");

    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });
    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "PUT" });

    expect(calls.map((call) => call.method)).toEqual(["GET", "POST", "PUT"]);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-1"]);
    expect(headerValues("PUT", "/api/v1/documents")).toEqual(["csrf-1"]);
  });

  it("keeps a caller-supplied Accept header", async () => {
    const { mem2Fetch } = await loadApi();
    liveSession("csrf-1");

    await mem2Fetch(`${ORIGIN}/api/v1/export`, {
      method: "POST",
      headers: { Accept: "application/x-ndjson" },
    });

    expect(calls[1].headers.get("Accept")).toBe("application/x-ndjson");
  });

  it("sends safe methods without a CSRF token and without bootstrapping one", async () => {
    const { mem2Fetch } = await loadApi();
    always(json({ documents: [] }));

    for (const method of ["GET", "HEAD", "OPTIONS"]) {
      await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method });
    }

    expect(calls.map((call) => call.method)).toEqual(["GET", "HEAD", "OPTIONS"]);
    for (const call of calls) {
      expect(call.headers.has("X-Mem2-CSRF")).toBe(false);
      expect(call.credentials).toBe("same-origin");
    }
  });

  it("does not attach a CSRF token to a request that carries its own bearer", async () => {
    const { mem2Fetch } = await loadApi();
    always(json({ ok: true }));

    await mem2Fetch(`${ORIGIN}/api/v1/documents`, {
      method: "POST",
      headers: { Authorization: "Bearer api-key" },
    });

    expect(calls).toHaveLength(1);
    expect(calls[0].headers.get("Authorization")).toBe("Bearer api-key");
    expect(calls[0].headers.has("X-Mem2-CSRF")).toBe(false);
  });

  it("passes session paths straight through", async () => {
    const { mem2Fetch } = await loadApi();
    responder = () => sessionResponse("csrf-3");

    const response = await mem2Fetch(`${ORIGIN}${SESSION_PATH}`, {
      method: "POST",
      headers: { Authorization: "Bearer token" },
    });

    expect(await response.json()).toEqual({
      csrf_token: "csrf-3",
      expires_at: "2026-01-01T00:00:00Z",
    });
    expect(calls).toHaveLength(1);
    expect(calls[0].path).toBe(SESSION_PATH);
    expect(calls[0].headers.has("X-Mem2-CSRF")).toBe(false);
  });

  it("sends no CSRF header when the session hands back an empty token", async () => {
    const { mem2Fetch } = await loadApi();
    responder = (call) =>
      call.path === SESSION_PATH && call.method === "GET"
        ? json({ csrf_token: "", expires_at: "2026-01-01T00:00:00Z" })
        : json({ ok: true });

    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });
    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });

    // An empty token is never kept, so every unsafe call re-reads the session
    // and still goes out without the header.
    expect(requests()).toEqual([
      `GET ${SESSION_PATH}`,
      "POST /api/v1/documents",
      `GET ${SESSION_PATH}`,
      "POST /api/v1/documents",
    ]);
    expect(headerValues("POST", "/api/v1/documents")).toEqual([null, null]);
  });

  it("refreshes and replays the request once when another tab rotated the token", async () => {
    const { mem2Fetch } = await loadApi();
    // Seed the token with one unsafe request, so the 403 models a rotation by
    // another tab after this page loaded.
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/ping`, { method: "POST" });
    calls = [];

    let posts = 0;
    responder = (call) => {
      if (call.method === "GET" && call.path === SESSION_PATH) return sessionResponse("csrf-2");
      posts += 1;
      if (posts === 1)
        return json({ error: "csrf", message: "Missing or invalid X-Mem2-CSRF header" }, 403);
      return json({ replayed: call.body });
    };

    const response = await mem2Fetch(`${ORIGIN}/api/v1/documents`, {
      method: "POST",
      body: JSON.stringify({ title: "A memory" }),
    });

    expect(response.ok).toBe(true);
    expect(await response.json()).toEqual({ replayed: '{"title":"A memory"}' });
    expect(calls.map((call) => call.method)).toEqual(["POST", "GET", "POST"]);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-1", "csrf-2"]);
    expect(calls[2].body).toBe('{"title":"A memory"}');
    expect(calls[2].body).toBe(calls[0].body);
  });

  it("does not retry a 403 that is not about the CSRF header", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/ping`, { method: "POST" });
    calls = [];

    responder = () => json({ error: "forbidden", message: "Not your memory" }, 403);

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents/1`, { method: "DELETE" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(403);
    expect((error as ApiErrorShape).message).toBe("Not your memory");
    expect(calls).toHaveLength(1);
    expect(calls[0].method).toBe("DELETE");
  });

  it("does not retry a safe method even when the 403 mentions the CSRF header", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    responder = () =>
      json({ error: "csrf", message: "Missing or invalid X-Mem2-CSRF header" }, 403);

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents`).catch((thrown: unknown) => thrown);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).message).toContain("X-Mem2-CSRF");
    expect(calls).toHaveLength(1);
    expect(calls[0].method).toBe("GET");
  });

  it("throws the second answer when the replay still fails", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/ping`, { method: "POST" });
    calls = [];

    responder = (call) =>
      call.method === "GET"
        ? sessionResponse("csrf-2")
        : json({ error: "csrf", message: "Missing or invalid X-Mem2-CSRF header" }, 403);

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(403);
    expect(calls.map((call) => call.method)).toEqual(["POST", "GET", "POST"]);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-1", "csrf-2"]);
  });

  it("propagates a failed CSRF refresh instead of bootstrapping", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    responder = () =>
      json({ error: "csrf", message: "Missing or invalid X-Mem2-CSRF header" }, 403);

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(403);
    expect(calls).toHaveLength(1);
    expect(calls[0].path).toBe(SESSION_PATH);
  });

  it("bootstraps a session from the proxy identity in forward-auth mode", async () => {
    const { mem2Fetch } = await loadApi();
    responder = (call) => {
      if (call.method === "GET" && call.path === SESSION_PATH)
        return json({ error: "unauthorized" }, 401);
      if (call.path === "/health") return json({ auth_mode: "forward-auth" });
      if (call.method === "POST" && call.path === SESSION_PATH) return sessionResponse("csrf-fa");
      return json({ ok: true });
    };

    await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" });

    expect(requests()).toEqual([
      `GET ${SESSION_PATH}`,
      "GET /health",
      `POST ${SESSION_PATH}`,
      "POST /api/v1/documents",
    ]);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-fa"]);
  });

  it("refuses unsafe requests when no session exists outside forward-auth mode", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    responder = (call) => {
      if (call.path === SESSION_PATH) return json({ error: "unauthorized" }, 401);
      return json({ auth_mode: "static" });
    };

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(401);
    expect((error as ApiErrorShape).code).toBe("unauthorized");
    expect((error as ApiErrorShape).message).toBe(m.api_not_signed_in());
    expect(requests()).toEqual([`GET ${SESSION_PATH}`, "GET /health"]);
  });

  it("shares one bootstrap across concurrent unsafe requests", async () => {
    const { mem2Fetch } = await loadApi();
    responder = (call) => {
      if (call.method === "GET" && call.path === SESSION_PATH)
        return json({ error: "unauthorized" }, 401);
      if (call.path === "/health") return json({ auth_mode: "forward-auth" });
      if (call.method === "POST" && call.path === SESSION_PATH) return sessionResponse("csrf-fa");
      return json({ ok: true });
    };

    const responses = await Promise.all([
      mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }),
      mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }),
    ]);

    expect(responses.every((response) => response.ok)).toBe(true);
    expect(calls.filter((call) => call.path === SESSION_PATH)).toHaveLength(2);
    expect(headerValues("POST", "/api/v1/documents")).toEqual(["csrf-fa", "csrf-fa"]);
  });

  it("throws ApiError with the fields the UI reads", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/ping`, { method: "POST" });
    calls = [];

    responder = () =>
      json({ error: "conflict", message: "Memory already exists", id: "doc-1" }, 409);

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).status).toBe(409);
    expect((error as ApiErrorShape).code).toBe("conflict");
    expect((error as ApiErrorShape).message).toBe("Memory already exists");
    expect((error as ApiErrorShape).detail).toEqual({
      error: "conflict",
      message: "Memory already exists",
      id: "doc-1",
    });
    expect(requests()).toEqual(["POST /api/v1/documents"]);
  });

  it("uses a plain-text body as the message", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/ping`, { method: "POST" });

    responder = () => new Response("upstream exploded", { status: 500 });

    const error = await mem2Fetch(`${ORIGIN}/api/v1/documents`, { method: "POST" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiErrorShape).message).toBe("upstream exploded");
    expect((error as ApiErrorShape).code).toBeNull();
    expect((error as ApiErrorShape).detail).toBe("upstream exploded");
  });

  it("falls back to the status text and then to the status code", async () => {
    const { ApiError, mem2Fetch } = await loadApi();
    liveSession("csrf-1");
    await mem2Fetch(`${ORIGIN}/api/v1/ping`, { method: "POST" });

    responder = () => new Response("", { status: 404, statusText: "Not Found" });
    const withStatusText = await mem2Fetch(`${ORIGIN}/api/v1/documents/1`, { method: "PUT" }).catch(
      (thrown: unknown) => thrown,
    );
    expect(withStatusText).toBeInstanceOf(ApiError);
    expect((withStatusText as ApiErrorShape).message).toBe("Not Found");
    expect((withStatusText as ApiErrorShape).detail).toBeNull();

    responder = () => new Response("", { status: 502 });
    const withoutStatusText = await mem2Fetch(`${ORIGIN}/api/v1/documents/1`, {
      method: "PUT",
    }).catch((thrown: unknown) => thrown);
    expect(withoutStatusText).toBeInstanceOf(ApiError);
    expect((withoutStatusText as ApiErrorShape).message).toBe("HTTP 502");
  });

  it("returns a JSON body untouched when the response is OK", async () => {
    const { mem2Fetch } = await loadApi();
    always(json({ documents: [{ id: "doc-1" }] }));

    const response = await mem2Fetch(`${ORIGIN}/api/v1/documents`);
    expect(response.status).toBe(200);
    expect(await response.json()).toEqual({ documents: [{ id: "doc-1" }] });
  });
});

describe("errorText", () => {
  it("reads the message of any Error", async () => {
    const { ApiError, errorText } = await loadApi();
    expect(errorText(new ApiError(401, "Not signed in", "unauthorized"))).toBe("Not signed in");
    expect(errorText(new TypeError("bad input"))).toBe("bad input");
  });

  it("stringifies anything else", async () => {
    const { errorText } = await loadApi();
    expect(errorText("plain failure")).toBe("plain failure");
    expect(errorText(42)).toBe("42");
    expect(errorText(null)).toBe("null");
    expect(errorText(undefined)).toBe("undefined");
  });
});

describe("failureText", () => {
  it("names timeouts and cancellations", async () => {
    const { failureText } = await loadApi();
    expect(failureText({ reason: "timeout" })).toBe(m.api_request_timed_out());
    expect(failureText({ reason: "aborted" })).toBe(m.api_request_cancelled());
  });

  it("falls back to the error's text", async () => {
    const { ApiError, failureText } = await loadApi();
    expect(failureText({ reason: "error", error: new ApiError(500, "Boom") })).toBe("Boom");
    expect(failureText({ reason: "error", error: "offline" })).toBe("offline");
    expect(failureText({ reason: "error" })).toBe("undefined");
  });
});

describe("isUnauthorized", () => {
  it("is true only for a 401 ApiError", async () => {
    const { ApiError, isUnauthorized } = await loadApi();
    expect(isUnauthorized(new ApiError(401, "Not signed in"))).toBe(true);
    expect(isUnauthorized(new ApiError(403, "Forbidden"))).toBe(false);
    expect(isUnauthorized(new Error("401"))).toBe(false);
    expect(isUnauthorized({ status: 401 })).toBe(false);
    expect(isUnauthorized(null)).toBe(false);
  });
});
