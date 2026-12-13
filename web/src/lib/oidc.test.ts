/**
 * Node-side unit tests for the authorization-code + PKCE flow in `./oidc`.
 *
 * The module reaches for `sessionStorage`, `location` and `fetch`; the node
 * test environment has none of them, so all three are replaced with recording
 * fakes (`crypto`, `btoa` and the `Response`/`URLSearchParams` objects stay the
 * real node ones). `loadHealth` is stubbed at `./api-client` instead of the
 * whole generated client, so the tests only describe what `oidc.ts` asks of it.
 * Each test re-imports the module with `vi.resetModules()` plus `vi.doMock`,
 * which keeps the mock factory from being hoisted out of the helper's scope.
 */
import { afterEach, describe, expect, it, vi } from "vitest";

import { m } from "#lib/paraglide/messages.js";

const SESSION_PATH = "/api/internal/session";
const VERIFIER = "mem2.oidc.verifier";
const STATE = "mem2.oidc.state";
const ISSUER = "mem2.oidc.issuer";
const TOKEN_ENDPOINT = "mem2.oidc.token_endpoint";
const REDIRECT = "mem2.oidc.redirect";
const KEYS = [VERIFIER, STATE, ISSUER, TOKEN_ENDPOINT, REDIRECT];

const ORIGIN = "https://mem2.example.org";
const ISSUER_URL = "https://idp.example.org/realms/mem2";
const DISCOVERY_URL = `${ISSUER_URL}/.well-known/openid-configuration`;
const AUTH_ENDPOINT = `${ISSUER_URL}/protocol/openid-connect/auth`;
const TOKEN_URL = `${ISSUER_URL}/protocol/openid-connect/token`;
const JWT = "header.payload.signature";

// The stubs are global to the worker, so each test hands back the node builtins.
afterEach(() => vi.unstubAllGlobals());

interface Call {
  url: string;
  method: string;
  headers: Headers;
  body: string | null;
}

interface Options {
  issuer?: string | null;
  clientId?: string | null;
  discovery?: unknown;
  discoveryStatus?: number;
  tokens?: Record<string, unknown>;
  tokenStatus?: number;
  tokenBody?: string | null;
  sessionStatus?: number;
}

let calls: Call[] = [];
let stored = new Map<string, string>();
let healthForced: (boolean | undefined)[] = [];
const healthState: { issuer: string | null; clientId: string | null } = {
  issuer: ISSUER_URL,
  clientId: "mem2-web",
};

/**
 * Installs the browser globals `oidc.ts` expects and imports it. `options`
 * describes what the health endpoint, the discovery document, the token
 * endpoint and the session route answer.
 */
async function loadOidc(options: Options = {}) {
  const {
    issuer = ISSUER_URL,
    clientId = "mem2-web",
    discovery,
    discoveryStatus,
    tokens = { access_token: "opaque-access", id_token: JWT, token_type: "Bearer" },
    tokenStatus,
    tokenBody,
    sessionStatus,
  } = options;

  vi.resetModules();
  calls = [];
  stored = new Map<string, string>();
  healthForced = [];

  const storage: Storage = {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => {
      stored.set(key, String(value));
    },
    removeItem: (key: string) => {
      stored.delete(key);
    },
    clear: () => {
      stored.clear();
    },
    key: (index: number) => [...stored.keys()][index] ?? null,
    get length() {
      return stored.size;
    },
  };

  vi.stubGlobal("sessionStorage", storage);
  vi.stubGlobal("location", { origin: ORIGIN, assign: vi.fn() });
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = input instanceof Request ? input.url : String(input);
    const body = init?.body;
    calls.push({
      url,
      method: init?.method ?? (input instanceof Request ? input.method : "GET"),
      headers: new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined)),
      body: body === undefined || body === null ? null : String(body),
    });

    if (url === DISCOVERY_URL) {
      return jsonResponse(
        discovery ?? {
          issuer: ISSUER_URL,
          authorization_endpoint: AUTH_ENDPOINT,
          token_endpoint: TOKEN_URL,
        },
        discoveryStatus ?? 200,
      );
    }
    if (url === TOKEN_URL) {
      return new Response(tokenBody ?? JSON.stringify(tokens), {
        status: tokenStatus ?? 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    if (url === SESSION_PATH) {
      return jsonResponse(
        sessionStatus && sessionStatus >= 400 ? { error: "unauthorized" } : { csrf_token: "csrf" },
        sessionStatus ?? 200,
      );
    }
    throw new Error(`Unexpected request to ${url}`);
  });

  // A stable holder the mock factory reads when the health call happens, so a
  // test can change what the instance advertises mid-flow.
  Object.assign(healthState, { issuer, clientId });
  vi.doMock("./api-client", () => ({
    loadHealth: (force?: boolean) => {
      healthForced.push(force);
      return Promise.resolve({
        auth_mode: "oidc",
        db_backend: "sqlite",
        embedding_dim: 1024,
        embedding_model: "test-model",
        oidc_client_id: healthState.clientId,
        oidc_issuer: healthState.issuer,
        ok: true,
        schema_version: 1,
        token_required: true,
        version: "0.1.1",
      });
    },
  }));

  return import("./oidc");
}

function jsonResponse(body: unknown, status: number): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function call(url: string, method?: string): Call {
  const matches = calls.filter(
    (entry) => entry.url === url && (!method || entry.method === method),
  );
  if (matches.length !== 1) throw new Error(`Expected one ${method ?? "any"} call to ${url}`);
  return matches[0];
}

function urls(): string[] {
  return calls.map((entry) => `${entry.method} ${entry.url}`);
}

/** Runs `beginOidcLogin` and returns the URL it left the app for. */
async function begin(api: { beginOidcLogin: () => Promise<void> }): Promise<URL> {
  await expect(api.beginOidcLogin()).resolves.toBeUndefined();
  const location = globalThis.location as unknown as { assign: ReturnType<typeof vi.fn> };
  expect(location.assign).toHaveBeenCalledTimes(1);
  return new URL(location.assign.mock.calls[0][0] as string);
}

function callbackUrl(authorize: URL, overrides: Record<string, string | null> = {}): string {
  const params = new URLSearchParams({
    code: "auth-code",
    state: authorize.searchParams.get("state") ?? "",
  });
  for (const [key, value] of Object.entries(overrides)) {
    if (value === null) params.delete(key);
    else params.set(key, value);
  }
  return params.toString();
}

describe("beginOidcLogin", () => {
  it("builds an authorization-code request with a PKCE challenge", async () => {
    const api = await loadOidc();
    const url = await begin(api);

    expect(url.origin).toBe(new URL(AUTH_ENDPOINT).origin);
    expect(url.pathname).toBe(new URL(AUTH_ENDPOINT).pathname);
    expect(url.searchParams.get("response_type")).toBe("code");
    expect(url.searchParams.get("client_id")).toBe("mem2-web");
    expect(url.searchParams.get("redirect_uri")).toBe(`${ORIGIN}/auth/callback`);
    expect(url.searchParams.get("scope")).toBe("openid profile email");
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");

    const state = url.searchParams.get("state");
    const challenge = url.searchParams.get("code_challenge");
    expect(state).toMatch(/^[A-Za-z0-9_-]+$/);
    expect(challenge).toMatch(/^[A-Za-z0-9_-]+$/);

    // The state is what the callback has to echo; the challenge is the stored
    // verifier hashed with SHA-256, and never the verifier itself.
    expect(stored.get(STATE)).toBe(state);
    const verifier = stored.get(VERIFIER);
    expect(verifier).toBeTruthy();
    expect(verifier).not.toBe(challenge);
    expect(verifier).toMatch(/^[A-Za-z0-9_-]{43,128}$/);
    expect(await sha256(verifier ?? "")).toBe(challenge);
  });

  it("stores everything the callback needs", async () => {
    const api = await loadOidc();
    await begin(api);

    expect([...stored.keys()].sort()).toEqual([...KEYS].sort());
    expect(stored.get(ISSUER)).toBe(ISSUER_URL);
    expect(stored.get(TOKEN_ENDPOINT)).toBe(TOKEN_URL);
    expect(stored.get(REDIRECT)).toBe(`${ORIGIN}/auth/callback`);
  });

  it("discovers the endpoints from the issuer", async () => {
    const api = await loadOidc();
    await begin(api);

    expect(urls()).toEqual([`GET ${DISCOVERY_URL}`]);
    expect(call(DISCOVERY_URL, "GET").headers.get("Accept")).toBe("application/json");
    // The health is re-read rather than taken from the client's cache.
    expect(healthForced).toEqual([true]);
  });

  it("trims a trailing slash from the issuer before discovering", async () => {
    const api = await loadOidc({ issuer: `${ISSUER_URL}//` });
    await begin(api);

    expect(urls()).toEqual([`GET ${DISCOVERY_URL}`]);
    expect(stored.get(ISSUER)).toBe(`${ISSUER_URL}//`);
  });

  it("reports a failed discovery with the status and stays put", async () => {
    const api = await loadOidc({ discoveryStatus: 502, discovery: {} });
    await expect(api.beginOidcLogin()).rejects.toThrow(
      m.api_oidc_discovery_failed({ status: 502 }),
    );
    const location = globalThis.location as unknown as { assign: ReturnType<typeof vi.fn> };
    expect(location.assign).not.toHaveBeenCalled();
  });

  it("reports a discovery document that lacks an endpoint", async () => {
    const api = await loadOidc({ discovery: { authorization_endpoint: AUTH_ENDPOINT } });
    await expect(api.beginOidcLogin()).rejects.toThrow(m.api_oidc_discovery_missing_endpoint());
  });

  it("refuses to start when the instance has no OIDC settings", async () => {
    const noIssuer = await loadOidc({ issuer: null });
    await expect(noIssuer.beginOidcLogin()).rejects.toThrow(m.api_oidc_not_configured());
    expect(calls).toHaveLength(0);

    const noClient = await loadOidc({ clientId: null });
    await expect(noClient.beginOidcLogin()).rejects.toThrow(m.api_oidc_not_configured());
    expect(calls).toHaveLength(0);
  });

  it("stores nothing when the flow cannot start", async () => {
    const api = await loadOidc({ discoveryStatus: 404, discovery: {} });
    await expect(api.beginOidcLogin()).rejects.toThrow();
    expect(stored.size).toBe(0);
  });
});

describe("completeOidcLogin", () => {
  it("exchanges the code and opens a session", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).resolves.toBeUndefined();

    expect(urls()).toEqual([`POST ${TOKEN_URL}`, `POST ${SESSION_PATH}`]);

    const exchange = call(TOKEN_URL, "POST");
    const body = new URLSearchParams(exchange.body ?? "");
    expect(body.get("grant_type")).toBe("authorization_code");
    expect(body.get("code")).toBe("auth-code");
    expect(body.get("redirect_uri")).toBe(`${ORIGIN}/auth/callback`);
    expect(body.get("client_id")).toBe("mem2-web");
    // The verifier is still stored while the exchange runs, and is the same
    // value the challenge was derived from.
    const verifier = body.get("code_verifier");
    expect(verifier).toBeTruthy();
    expect(await sha256(verifier ?? "")).toBe(authorize.searchParams.get("code_challenge"));
    expect(exchange.headers.get("Content-Type")).toBe("application/x-www-form-urlencoded");
    expect(exchange.headers.get("Accept")).toBe("application/json");

    expect(call(SESSION_PATH, "POST").headers.get("Authorization")).toBe(`Bearer ${JWT}`);
    // `beginOidcLogin` and `completeOidcLogin` each ask the client for fresh health.
    expect(healthForced).toEqual([true, true]);
  });

  it("prefers an access token that is already a JWT", async () => {
    const api = await loadOidc({ tokens: { access_token: JWT, id_token: "opaque-id" } });
    const authorize = await begin(api);
    calls = [];

    await api.completeOidcLogin(callbackUrl(authorize));

    expect(call(SESSION_PATH, "POST").headers.get("Authorization")).toBe(`Bearer ${JWT}`);
  });

  it("falls back to the id_token when the access token is opaque", async () => {
    const api = await loadOidc({ tokens: { access_token: "opaque-access", id_token: JWT } });
    const authorize = await begin(api);
    calls = [];

    await api.completeOidcLogin(callbackUrl(authorize));

    expect(call(SESSION_PATH, "POST").headers.get("Authorization")).toBe(`Bearer ${JWT}`);
  });

  it("uses an opaque access token when neither token is a JWT", async () => {
    const api = await loadOidc({
      tokens: { access_token: "opaque-access", id_token: "opaque-id" },
    });
    const authorize = await begin(api);
    calls = [];

    await api.completeOidcLogin(callbackUrl(authorize));

    expect(call(SESSION_PATH, "POST").headers.get("Authorization")).toBe("Bearer opaque-access");
  });

  it("uses an id_token alone", async () => {
    const api = await loadOidc({ tokens: { id_token: "opaque-id" } });
    const authorize = await begin(api);
    calls = [];

    await api.completeOidcLogin(callbackUrl(authorize));

    expect(call(SESSION_PATH, "POST").headers.get("Authorization")).toBe("Bearer opaque-id");
  });

  it("clears every stored value after a successful login", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);

    await api.completeOidcLogin(callbackUrl(authorize));

    for (const key of KEYS) expect(stored.has(key)).toBe(false);
  });

  it("reports the provider's error parameters", async () => {
    const api = await loadOidc();
    await begin(api);
    calls = [];

    await expect(
      api.completeOidcLogin("error=access_denied&error_description=User+cancelled+the+login"),
    ).rejects.toThrow("User cancelled the login");
    await expect(api.completeOidcLogin("error=access_denied")).rejects.toThrow("access_denied");
    expect(calls).toHaveLength(0);
  });

  it("rejects a callback whose state does not match", async () => {
    const api = await loadOidc();
    await begin(api);
    calls = [];

    const forged = new URLSearchParams({ code: "auth-code", state: "some-other-state" });
    await expect(api.completeOidcLogin(forged.toString())).rejects.toThrow(
      m.api_oidc_callback_state_mismatch(),
    );
    expect(calls).toHaveLength(0);
  });

  it("rejects a callback that is missing the code or the state", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize, { code: null }))).rejects.toThrow(
      m.api_oidc_callback_state_mismatch(),
    );
    await expect(api.completeOidcLogin(callbackUrl(authorize, { state: null }))).rejects.toThrow(
      m.api_oidc_callback_state_mismatch(),
    );
    await expect(api.completeOidcLogin("")).rejects.toThrow(m.api_oidc_callback_state_mismatch());
    expect(calls).toHaveLength(0);
  });

  it("rejects a callback when no state was stored", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    stored.delete(STATE);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_callback_state_mismatch(),
    );
    expect(calls).toHaveLength(0);
  });

  it("keeps the stored values when the callback is rejected", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);

    await expect(
      api.completeOidcLogin(callbackUrl(authorize, { state: "wrong" })),
    ).rejects.toThrow();
    // Nothing is cleaned up, so the callback can be tried again.
    expect(stored.has(STATE)).toBe(true);
    expect(stored.has(VERIFIER)).toBe(true);
  });

  it("reports a missing verifier", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    stored.delete(VERIFIER);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_verifier_missing(),
    );
    expect(calls).toHaveLength(0);
  });

  it("reports a missing redirect_uri as a missing verifier", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    stored.delete(REDIRECT);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_verifier_missing(),
    );
    expect(calls).toHaveLength(0);
  });

  it("rediscovers the token endpoint when it was not stored", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    stored.delete(TOKEN_ENDPOINT);
    calls = [];

    await api.completeOidcLogin(callbackUrl(authorize));

    expect(urls()).toEqual([`GET ${DISCOVERY_URL}`, `POST ${TOKEN_URL}`, `POST ${SESSION_PATH}`]);
    // The rediscovered endpoint is used but not written back to storage.
    expect(stored.has(TOKEN_ENDPOINT)).toBe(false);
  });

  it("reports a missing issuer when neither the endpoint nor the issuer is stored", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    stored.delete(TOKEN_ENDPOINT);
    stored.delete(ISSUER);
    // Without an issuer there is nothing to rediscover the endpoints from.
    healthState.issuer = null;
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_issuer_missing(),
    );
    expect(calls).toHaveLength(0);
  });

  it("refuses to finish when the instance has no OIDC client id", async () => {
    const api = await loadOidc();
    const authorize = await begin(api);
    calls = [];

    // The instance's advertised settings can change between the two calls.
    healthState.clientId = null;

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_not_configured(),
    );
    expect(calls).toHaveLength(0);
  });

  it("reports the token endpoint's error description", async () => {
    const api = await loadOidc({
      tokenStatus: 400,
      tokens: { error: "invalid_grant", error_description: "Code expired" },
    });
    const authorize = await begin(api);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow("Code expired");
    expect(stored.has(VERIFIER)).toBe(true);
  });

  it("falls back to the error code, then to the status message", async () => {
    const api = await loadOidc({ tokenStatus: 400, tokens: { error: "invalid_request" } });
    const authorize = await begin(api);
    calls = [];
    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow("invalid_request");

    const blank = await loadOidc({ tokenStatus: 500, tokens: {} });
    const second = await begin(blank);
    await expect(blank.completeOidcLogin(callbackUrl(second))).rejects.toThrow(
      m.api_oidc_token_endpoint_answered({ status: 500 }),
    );
  });

  it("treats an unparseable token answer as no tokens", async () => {
    const api = await loadOidc({ tokenBody: "<html>oops</html>" });
    const authorize = await begin(api);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_no_access_token(),
    );
    expect(urls()).toEqual([`POST ${TOKEN_URL}`]);
  });

  it("treats an empty token answer as no tokens", async () => {
    const api = await loadOidc({ tokenBody: "" });
    const authorize = await begin(api);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_no_access_token(),
    );
  });

  it("reports a successful token answer that carries no token", async () => {
    const api = await loadOidc({ tokens: { token_type: "Bearer", expires_in: 3600 } });
    const authorize = await begin(api);
    calls = [];

    await expect(api.completeOidcLogin(callbackUrl(authorize))).rejects.toThrow(
      m.api_oidc_no_access_token(),
    );
    expect(urls()).toEqual([`POST ${TOKEN_URL}`]);
  });

  it("keeps the stored values when the session exchange fails", async () => {
    const api = await loadOidc({ sessionStatus: 401 });
    const authorize = await begin(api);
    calls = [];

    const error = await api
      .completeOidcLogin(callbackUrl(authorize))
      .catch((thrown: unknown) => thrown);
    expect((error as Error).name).toBe("ApiError");
    expect((error as { status: number }).status).toBe(401);
    expect(urls()).toEqual([`POST ${TOKEN_URL}`, `POST ${SESSION_PATH}`]);
    // Cleanup only runs once a session exists, so the login can be retried.
    expect(stored.has(VERIFIER)).toBe(true);
    expect(stored.has(STATE)).toBe(true);
  });
});

async function sha256(value: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
  let binary = "";
  for (const byte of new Uint8Array(digest)) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
