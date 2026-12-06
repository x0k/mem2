---
default: patch
---

# Fix the extension options page

The options page crashed on load with `Uncaught ReferenceError: process is not
defined`. Vite does not replace `process.env.NODE_ENV` in library mode, and the
Svelte Flow dependency reads it at runtime, so the released bundle shipped the
reference to the browser. The extension build now pins it to `production`.
