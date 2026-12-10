// Options mount point.
//
// The UI itself is Options.svelte. Keeping the mount in a tiny module gives Vite
// a normal TypeScript entry and leaves the HTML shell free of inline scripts,
// which the extension CSP would reject.

import { themeManager } from "mem2-ui/theme.svelte.js";
import { mount } from "svelte";

import Options from "./Options.svelte";
import { extensionThemeAdapter } from "./theme";

// Tailwind + the shared mem2 theme; generated utilities for the shared
// components (and any Tailwind classes used on the options page itself)
// land in options.css next to the component styles.
import "mem2-ui/theme.css";

const target = document.getElementById("app");
if (!target) throw new Error("missing #app");

// Load the saved theme before mounting so the page never paints in the
// wrong palette; init never rejects (it falls back to "system").
void themeManager
  .init(extensionThemeAdapter)
  .catch(() => {})
  .then(() => mount(Options, { target }));
