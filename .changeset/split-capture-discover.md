---
default: patch
---

# Split capture and discovery out of the search page

The web UI now serves search at `/`, capture at `/capture`, and web discovery at
`/discover`, each with its own navigation entry. Previously all three panels were
stacked on the home route, so the page mixed a read-only search with two write
flows and offered two look-alike search boxes with different behaviour.
