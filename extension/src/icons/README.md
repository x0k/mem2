# Toolbar icons

These PNGs are generated from the docs favicon (`docs/public/favicon.svg`) with
a status dot added in the bottom-right corner:

- `base-*` — the favicon alone, for the manifest and the “off” state.
- `ready-*` — green dot, the page qualifies for automatic capture.
- `skip-*` — gray dot, a rule or the page skipped it.
- `queued-*` — amber dot, reading or waiting in the outbox.
- `error-*` — red dot, the last attempt failed or the key was rejected.

Each variant exists at 16, 32, 48 and 128 px. The worker swaps them per tab with
`chrome.action.setIcon`; the manifest names `base-*` as the default.

The dot uses the same viewBox as the favicon:

```svg
<circle cx="52" cy="52" r="13" fill="#22c55e" stroke="#111827" stroke-width="5" />
```

Regenerate with Inkscape (or any SVG rasteriser) at each size, for example:

```sh
inkscape ready.svg --export-type=png --export-filename=ready-16.png -w 16 -h 16
```
