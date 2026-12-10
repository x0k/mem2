// Popup mount point.
//
// The UI itself is Popup.svelte. Keeping the mount in a tiny module gives Vite a
// normal TypeScript entry and leaves the HTML shell free of inline scripts,
// which the extension CSP would reject.

import { mount } from "svelte";

import Popup from "./Popup.svelte";

// Tailwind + the shared mem2 theme; generated utilities for the shared
// components (and any Tailwind classes used in the popup itself) land in
// popup.css next to the component styles.
import "mem2-ui/theme.css";

const target = document.getElementById("app");
if (!target) throw new Error("missing #app");

mount(Popup, { target });
