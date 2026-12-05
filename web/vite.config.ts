import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

// The production build is embedded into the Rust binary from `web/dist/`.
// `fallback` turns the app into an SPA: the Rust server answers unknown
// client-side routes with this shell, and SvelteKit's router takes over.
// `pnpm run dev` proxies the API to a locally running `cargo run`, so the SPA can
// be developed against the real backend without CORS.
export default defineConfig({
  plugins: [
    tailwindcss(),
    sveltekit({
      adapter: adapter({
        pages: "dist",
        assets: "dist",
        fallback: "index.html",
      }),
    }),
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
        "/documents",
        "/api",
        "/admin",
      ].map((path) => [path, "http://127.0.0.1:8799"]),
    ),
  },
});
