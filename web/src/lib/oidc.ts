import { createSession, loadHealth } from "./api";

const VERIFIER = "mem2.oidc.verifier";
const STATE = "mem2.oidc.state";
const ISSUER = "mem2.oidc.issuer";
const TOKEN_ENDPOINT = "mem2.oidc.token_endpoint";
const REDIRECT = "mem2.oidc.redirect";

interface Discovery {
  issuer?: string;
  authorization_endpoint: string;
  token_endpoint: string;
}

interface TokenResponse {
  access_token?: string;
  id_token?: string;
  token_type?: string;
  expires_in?: number;
  error?: string;
  error_description?: string;
}

function base64url(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function randomValue(byteLength = 48): string {
  const bytes = new Uint8Array(byteLength);
  crypto.getRandomValues(bytes);
  return base64url(bytes);
}

async function challenge(verifier: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
  return base64url(new Uint8Array(digest));
}

function discoveryUrl(issuer: string): string {
  return `${issuer.replace(/\/+$/, "")}/.well-known/openid-configuration`;
}

async function discovery(issuer: string): Promise<Discovery> {
  const response = await fetch(discoveryUrl(issuer), {
    headers: { Accept: "application/json" },
  });
  if (!response.ok) {
    throw new Error(`OIDC discovery failed with ${response.status}`);
  }
  const document = (await response.json()) as Partial<Discovery>;
  if (!document.authorization_endpoint || !document.token_endpoint) {
    throw new Error("OIDC discovery is missing the authorization or token endpoint");
  }
  return document as Discovery;
}

/** Starts the authorization-code flow with PKCE. The browser leaves the app. */
export async function beginOidcLogin(): Promise<void> {
  const health = await loadHealth(true);
  if (!health.oidc_issuer || !health.oidc_client_id) {
    throw new Error("this instance is not configured for OIDC login");
  }
  const document = await discovery(health.oidc_issuer);
  const verifier = randomValue();
  const state = randomValue(24);
  const redirectUri = `${location.origin}/auth/callback`;

  sessionStorage.setItem(VERIFIER, verifier);
  sessionStorage.setItem(STATE, state);
  sessionStorage.setItem(ISSUER, health.oidc_issuer);
  sessionStorage.setItem(TOKEN_ENDPOINT, document.token_endpoint);
  sessionStorage.setItem(REDIRECT, redirectUri);

  const url = new URL(document.authorization_endpoint);
  url.searchParams.set("response_type", "code");
  url.searchParams.set("client_id", health.oidc_client_id);
  url.searchParams.set("redirect_uri", redirectUri);
  url.searchParams.set("scope", "openid profile email");
  url.searchParams.set("state", state);
  url.searchParams.set("code_challenge", await challenge(verifier));
  url.searchParams.set("code_challenge_method", "S256");
  location.assign(url.toString());
}

function looksLikeJwt(token: string | undefined): boolean {
  return Boolean(token && token.split(".").length === 3);
}

/**
 * Completes the callback: verifies `state`, exchanges the code with the PKCE
 * verifier, and trades the returned token for an HttpOnly session cookie.
 */
export async function completeOidcLogin(search: string): Promise<void> {
  const params = new URLSearchParams(search);
  const oidcError = params.get("error");
  if (oidcError) {
    throw new Error(params.get("error_description") || oidcError);
  }
  const code = params.get("code");
  const state = params.get("state");
  const expectedState = sessionStorage.getItem(STATE);
  const verifier = sessionStorage.getItem(VERIFIER);
  const issuer = sessionStorage.getItem(ISSUER);
  const redirectUri = sessionStorage.getItem(REDIRECT);
  let tokenEndpoint = sessionStorage.getItem(TOKEN_ENDPOINT);

  if (!code || !state || !expectedState || state !== expectedState) {
    throw new Error("the OIDC callback state does not match; start the login again");
  }
  if (!verifier || !redirectUri) {
    throw new Error("the OIDC login verifier is missing; start the login again");
  }
  if (!tokenEndpoint) {
    if (!issuer) throw new Error("the OIDC issuer is missing; start the login again");
    tokenEndpoint = (await discovery(issuer)).token_endpoint;
  }

  const health = await loadHealth(true);
  if (!health.oidc_client_id) {
    throw new Error("this instance is not configured for OIDC login");
  }

  const body = new URLSearchParams({
    grant_type: "authorization_code",
    code,
    redirect_uri: redirectUri,
    client_id: health.oidc_client_id,
    code_verifier: verifier,
  });
  const response = await fetch(tokenEndpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/x-www-form-urlencoded",
      Accept: "application/json",
    },
    body,
  });
  const text = await response.text();
  let tokens: TokenResponse;
  try {
    tokens = text ? (JSON.parse(text) as TokenResponse) : {};
  } catch {
    tokens = {};
  }
  if (!response.ok) {
    throw new Error(
      tokens.error_description || tokens.error || `the token endpoint answered ${response.status}`,
    );
  }
  // The server verifies JWTs, so prefer whichever token is a JWT; many providers
  // issue an opaque access token alongside a signed id_token.
  const token =
    (looksLikeJwt(tokens.access_token) ? tokens.access_token : undefined) ??
    (looksLikeJwt(tokens.id_token) ? tokens.id_token : undefined) ??
    tokens.access_token ??
    tokens.id_token;
  if (!token) {
    throw new Error("the token endpoint returned no access token");
  }
  await createSession(token);

  for (const key of [VERIFIER, STATE, ISSUER, TOKEN_ENDPOINT, REDIRECT]) {
    sessionStorage.removeItem(key);
  }
}
