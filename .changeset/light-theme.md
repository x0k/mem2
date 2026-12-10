---
default: minor
---

# Light theme with a System/Light/Dark switch

The web app and the browser extension (popup and options pages) gain a
light theme alongside the existing dark one, selectable from a new
System / Light / Dark segmented control in the app header, the extension
popup header and the options header. "System" — the default — follows the
operating system's `prefers-color-scheme` setting live; an explicit Light
or Dark choice overrides it and is remembered per browser profile
(`localStorage` on the web, `chrome.storage.local` in the extension,
deliberately outside the synced settings backup).

The shared `mem2-ui` package carries the feature: `tokens.css` grew a
light palette reached through a `data-theme` attribute plus the media
query, a reactive `themeManager` (`theme.svelte.ts`) owns the preference
and derives the resolved theme from the OS via Svelte's `MediaQuery`, and
`ThemeToggle` renders the control. Each app injects only its persistence
adapter. The choice is stamped before first paint (a blocking inline
script in the web shell; the extension entries load it before mounting),
and the two graph editors, node accents, the highlighter toolbar and the
server's placeholder page were tokenised so nothing stays hard-coded to
the dark palette.
