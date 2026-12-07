import { fileURLToPath } from "node:url";

import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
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
        if (
          req.method !== "GET" ||
          !req.headers.accept?.includes("text/html") ||
          hasSessionCookie(req.headers.cookie)
        ) {
          next();
          return;
        }
        signIn(token)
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
    plugins: [
      tailwindcss(),
      sveltekit({
        adapter: adapter({
          pages: "dist",
          assets: "dist",
          fallback: "index.html",
        }),
      }),
      ...(authMode === "static" && token ? [devSignIn(token)] : []),
    ],
    server: {
      proxy: Object.fromEntries(
        [
          "/health",
          "/capture",
          "/search",
          "/discover",
          "/decide",
          "/tags",
          "/taxonomy",
          "/documents",
          "/api",
          "/admin",
        ].map((path) => [path, API]),
      ),
    },
  };
});
