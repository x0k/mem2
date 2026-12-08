# Site registries

These are optional starter lists for the browser extension. They are **not
bundled with the extension** and are not loaded automatically: add a **Site
list** node to the capture pipeline and upload them in that node's settings panel.

- `en.json` — English-language and global services: webmail, social, search,
  streaming, shopping, travel, banking, jobs, app dashboards, AI assistants and
  online tools.
- `ru.json` — Russian services: portals, mail, social, marketplaces, banks,
  government, streaming, jobs, travel, telecom, AI assistants, online tools and
  news home pages.

Upload both for full coverage, or only the one you need. A registry only removes
pages from **automatic** capture; the popup, context menu and keyboard shortcuts
still capture any page manually.

## Format

```json
{
  "Webmail": [
    { "hostname": "mail.example.com" },
    { "hostname": "*.mail.example.com" }
  ],
  "Search": [
    { "hostname": "*.example.org", "pathname": "/search*" },
    "https://example.net/docs/*"
  ]
}
```

- The file name is the registry name: `en.json` becomes `en`. Uploading the same
  file name again replaces the earlier registry.
- Top-level keys are categories. They only group entries inside the file; the
  extension flattens them and does not use them for matching.
- An object is a [`URLPattern`](https://developer.mozilla.org/docs/Web/API/URLPattern)
  input: `hostname`, `pathname`, `protocol`, `port`, `search`, `hash`, `baseURL`.
  `{ "hostname": "example.com" }` matches the apex only;
  `{ "hostname": "*.example.com" }` matches subdomains only. List both when you
  mean both.
- A string must be a full URLPattern string with a scheme, for example
  `"*://example.com/*"` or `"https://example.org/docs/*"`. Bare hosts such as
  `"example.com"` are not valid.

The starter lists use objects and include an apex entry and a `*.` entry for each
host, so they cover the host and its subdomains.

These lists are deliberately broad. Delete any line for a site you do want
captured automatically; manual capture is always available regardless.
