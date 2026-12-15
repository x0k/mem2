---
default: minor
---

# Web search (Discover) is a public API, and the desktop GUI gains it

`POST /api/internal/discover` moves to `POST /api/v1/discover` — the
session-only internal path is retired. Like `/api/v1/decide`, the route
now accepts a bearer credential (`MEM2_TOKEN`, an OIDC JWT, or an API
key) as well as a browser session, so standalone clients can run web
search; a bearer key may therefore spend upstream search quota, the one
capability that crossed over from the session-only surface. Everything
else internal (keys, consolidation, the deriving create) stays
session-only. The bundled web app is the only internal consumer and
ships in lockstep, so no client-visible breakage remains.

With discover public, the desktop GUI's search page gains the same
three-state **Web results** toggle as the web app (off / below / two
columns, persisted locally): web results appear beside the memory
cards for the same query, and **Capture** saves one through the GUI's
usual `POST /api/v1/documents` path. The panel itself moves into the
shared `mem2-ui` package with its transport (web-search call, capture
call, failure formatting) and copy injected by each host, so the web
app and the GUI now render — and test — one implementation. The search
block above it (mode/filter form, category chips, request derivation,
debounce, discover toggle and layout) moves into the same package as a
shared `SearchPanel` for the same reason: both apps now keep only their
transport and copy wiring, and the web app's category chips show the
server's used labels like the GUI's do instead of a fixed variant list.
