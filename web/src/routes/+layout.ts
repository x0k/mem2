// The app is a client-rendered SPA embedded in the Rust binary. The server has
// no Node runtime and no per-request rendering, so every page uses the static
// fallback shell and runs in the browser.
export const ssr = false;
export const prerender = false;
