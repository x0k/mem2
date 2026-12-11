---
default: minor
---

# Firefox build of the mem2 Capture extension

The extension is now also available for Firefox: releases ship `mem2-extension-<version>-firefox.zip` next to the Chromium package, with the same automatic capture, manual capture, highlights, and YouTube transcripts as on Chromium. Load it via `about:debugging` (**Load Temporary Add-on…**) — a temporary add-on is removed when Firefox restarts, and permanent installs await Mozilla signing.

Requirements changed for Chromium, too: the extension now needs Chrome/ Chromium 148 or newer (current Edge, Brave, and Vivaldi releases qualify), and Firefox 128 or newer. Older browsers will refuse to load it.
