import { fileURLToPath } from "node:url";

import { paraglideVitePlugin } from "@inlang/paraglide-js";
import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import Icons from "unplugin-icons/vite";
import { defineConfig, loadEnv, type Plugin } from "vite";

const SESSION_COOKIE = "__Host-mem2_session";

/**
 * Dev-proxy target from the repository `.env`'s `MEM2_ADDR` (the same file
 * the token is read from below), so moving the backend off the default
 * `127.0.0.1:8799` (`server/src/config.rs` `DEFAULT_ADDR`) cannot silently
 * strand the dev sign-in and proxy on a dead port. A wildcard bind
 * (`0.0.0.0`, `[::]`) is dialled via loopback instead.
 */
function apiBase(addr: string | undefined): string {
  const value = addr?.trim();
  if (!value) return "http://127.0.0.1:8799";
  if (/^https?:\/\//i.test(value)) return value.replace(/\/+$/, "");
  const sep = value.lastIndexOf(":");
  const host = sep > 0 ? value.slice(0, sep) : value;
  const port = sep > 0 ? value.slice(sep) : "";
  const dialable =
    host === "" || host === "0.0.0.0" || host === "::" || host === "[::]" ? "127.0.0.1" : host;
  return `http://${dialable}${port}`;
}

// The production build is embedded into the Rust binary from `web/dist/`.
// `fallback` turns the app into an SPA: the Rust server answers unknown
// client-side routes with this shell, and SvelteKit's router takes over.
// `pnpm run dev` proxies the API to a locally running `cargo run`, so the SPA can
// be developed against the real backend without CORS.
//
// In static-token mode the dev server also trades `MEM2_TOKEN` from the
// repository `.env` for a session cookie on the first page load. The token stays
// in the dev server; the browser gets the same opaque session a manual sign-in
// would create, so `/api/v1/me` and `/api/internal/keys` work without a login step.
function devSignIn(token: string, api: string): Plugin {
  return {
    name: "mem2-dev-sign-in",
    apply: "serve",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if (req.method !== "GET" || !req.headers.accept?.includes("text/html")) {
          next();
          return;
        }
        // A cookie can outlive the session it names: the server deletes expired
        // rows, and changing the token or auth mode invalidates the session on
        // the next request. Checking the cookie rather than assuming it works
        // keeps a stale one from turning every API call into "missing
        // Authorization header" until the browser is cleared by hand.
        withSession(token, api, req.headers.cookie)
          .then((cookie) => {
            if (cookie) res.setHeader("Set-Cookie", cookie);
          })
          .catch((error: unknown) => {
            server.config.logger.warn(`mem2 dev sign-in failed: ${String(error)}`);
          })
          .finally(next);
      });
    },
  };
}

function hasSessionCookie(header: string | undefined): boolean {
  return header?.split(";").some((pair) => pair.trim().startsWith(`${SESSION_COOKIE}=`)) ?? false;
}

/** A fresh cookie when the browser has none, or when the one it has is dead. */
async function withSession(
  token: string,
  api: string,
  header: string | undefined,
): Promise<string | null> {
  if (await hasLiveSession(api, header)) return null;
  return signIn(token, api);
}

async function hasLiveSession(api: string, header: string | undefined): Promise<boolean> {
  if (!hasSessionCookie(header)) return false;
  const response = await fetch(`${api}/api/v1/me`, { headers: { cookie: header ?? "" } });
  return response.ok;
}

async function signIn(token: string, api: string): Promise<string | null> {
  const response = await fetch(`${api}/api/internal/session`, {
    method: "POST",
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!response.ok) {
    throw new Error(`${response.status} ${await response.text()}`);
  }
  return response.headers.get("set-cookie");
}

export default defineConfig(({ mode }) => {
  const root = fileURLToPath(new URL("..", import.meta.url));
  const env = loadEnv(mode, root, "");
  const token = env.MEM2_TOKEN?.trim();
  const authMode = env.MEM2_AUTH_MODE?.trim() || "static";
  const api = apiBase(env.MEM2_ADDR);

  return {
    // Compiler options (outdir, strategy) live in project.inlang/paraglide.config.mjs,
    // shared with the CLI compile step that check/test run before typechecking.
    plugins: [
      paraglideVitePlugin({ project: "./project.inlang" }),
      tailwindcss(),
      sveltekit({
        adapter: adapter({
          pages: "dist",
          assets: "dist",
          fallback: "index.html",
        }),
      }),
      // Icons are compiled on demand from the installed iconify JSON set, so
      // the page bundles stay self-contained (no runtime icon font).
      Icons({ compiler: "svelte" }),
      ...(authMode === "static" && token ? [devSignIn(token, api)] : []),
    ],
    // mem2-ui's urlcanon module inlines its .wasm as a data URL (?inline);
    // without this Vite tries to parse the asset as JS.
    assetsInclude: ["**/*.wasm"],
    server: {
      // `/api` covers both the public `/api/v1/*` and the session-only
      // `/api/internal/*` spaces the SPA calls; `/health` is the ops probe
      // the shell polls. `/capture` needs no entry: it is only an SPA page
      // route now (the write route is `POST /api/internal/documents`), so
      // Vite serves the shell for it directly.
      proxy: {
        ...Object.fromEntries(["/health", "/api"].map((path) => [path, api])),
      },
    },
  };
});
