import { redirect } from "@sveltejs/kit";

// API keys used to live on their own page. Keep the old URL working for
// bookmarks and for the browser extension's "open keys" button.
export function load(): never {
  redirect(307, "/account");
}
