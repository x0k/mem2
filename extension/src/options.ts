// Options mount point.
//
// The UI itself is Options.svelte. Keeping the mount in a tiny module gives Vite
// a normal TypeScript entry and leaves the HTML shell free of inline scripts,
// which the extension CSP would reject.

import { mount } from "svelte";

import Options from "./Options.svelte";

const target = document.getElementById("app");
if (!target) throw new Error("missing #app");

mount(Options, { target });
