---
default: minor
---

# English/Russian language setting in the web app and the extension

Both UIs gain an EN/RU language switch next to the theme control (web
app header, extension popup header and options header), remembered per
browser profile and detected from the browser's preferred language on
first use. The web app uses Paraglide JS v3 (ICU message format) with a
stored-preference strategy — the SPA is client-rendered inside the Rust
binary, so there are no localized URLs: switching persists the choice
(`localStorage`, mirrored to a cookie) and reloads the same page in the
new language. The extension compiles its own Paraglide catalog for the
popup and options pages and switches in place: the locale lives in
`chrome.storage.local` (deliberately outside the synced settings
backup, like the theme), and an overwritten `getLocale()` reading the
shared `localeManager` state re-renders every message without a reload.

The shared `mem2-ui` package carries a `localeManager` next to the
theme manager plus a `LanguageToggle`, and a `SegmentedControl` base
component (bindable value, radiogroup keyboard support) that now backs
the theme/language toggles, the web search filter groups, and the
popup's per-site Allow/Block rules; the few strings the shared
components render themselves (theme names, dismiss, loading) come from
a small dictionary there, and the page-injected highlighter toolbar
receives its localized strings from the worker as injection arguments.
Catalogs live in `web/messages/` (342 messages) and
`extension/messages/` (290 messages); `compile:i18n` regenerates the
git-ignored output before typecheck/test, and `check:i18n` (inlang
check) runs as part of both packages' `verify`.

Strings composed outside the page bundles — the extension worker's
diagnostic reasons/errors and server API messages — remain English;
everything the pages render around them is localized.
