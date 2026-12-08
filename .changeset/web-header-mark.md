---
default: patch
---

# Add the app mark and a configurable title to the web header

The web header now shows the mem2 mark next to the instance title, `mem2` by default. Set `MEM2_TITLE` to change it: the value is injected into the SPA shell and also used as the browser tab title. Up to 48 characters; unset or blank falls back to `mem2`.

The mark is larger and sits in the same rounded tile as the favicon; the favicon (web and docs) now uses the app's panel and ink colours with a hairline border, so the tab icon matches the header.
