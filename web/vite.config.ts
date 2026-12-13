import { fileURLToPath } from "node:url";

import { paraglideVitePlugin } from "@inlang/paraglide-js";
import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import Icons from "unplugin-icons/vite";
import { defineConfig, loadEnv, type Plugin } from "vite";

const API = "http://127.0.0.1:8799";
const SESSION_COOKIE = "__Host-mem2_session";

// The production build is embedded into the Rust binary from `web/dist/`.
// `fallback` turns the app into an SPA: the Rust server answers unknown
// client-side routes with this shell, and SvelteKit's router takes over.
// `pnpm run dev` proxies the API to a locally running `cargo run`, so the SPA can
// be developed against the real backend without CORS.
//
// In static-token mode the dev server also trades `MEM2_TOKEN` from the
// repository `.env` for a session cookie on the first page load. The token stays
// in the dev server; the browser gets the same opaque session a manual sign-in
// would create, so `/api/me` and `/api/keys` work without a login step.
function devSignIn(token: string): Plugin {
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
        withSession(token, req.headers.cookie)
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
async function withSession(token: string, header: string | undefined): Promise<string | null> {
  if (await hasLiveSession(header)) return null;
  return signIn(token);
}

async function hasLiveSession(header: string | undefined): Promise<boolean> {
  if (!hasSessionCookie(header)) return false;
  const response = await fetch(`${API}/api/me`, { headers: { cookie: header ?? "" } });
  return response.ok;
}

async function signIn(token: string): Promise<string | null> {
  const response = await fetch(`${API}/api/session`, {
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
      ...(authMode === "static" && token ? [devSignIn(token)] : []),
    ],
    // mem2-ui's urlcanon module inlines its .wasm as a data URL (?inline);
    // without this Vite tries to parse the asset as JS.
    assetsInclude: ["**/*.wasm"],
    server: {
      proxy: {
        ...Object.fromEntries(
          [
            "/health",
            "/capture",
            "/search",
            "/discover",
            "/decide",
            "/consolidation",
            "/categories",
            "/documents",
            "/api",
            "/admin",
          ].map((path) => [path, API]),
        ),
        // `/capture` is also the SPA route's path. Document navigations
        // (Accept: text/html) must stay on the dev server, which serves
        // the app shell for the router; everything else (the panel's
        // POSTs) still proxies to the API. Without this, a direct load
        // or refresh of /capture fetches the backend's production shell
        // and its hashed assets 404 on the dev origin.
        "/capture": {
          target: API,
          bypass: (req) => (req.headers.accept?.includes("text/html") ? req.url : undefined),
        },
      },
    },
  };
});
