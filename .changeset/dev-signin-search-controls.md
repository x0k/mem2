---
default: patch
---

# Fix web dev sign-in after the API split; search controls polish

The Vite dev server's automatic sign-in still called the retired `/api/me` and `/api/session` routes, so a page load never received a session cookie and the dev app started unauthenticated. It now uses `/api/v1/me` and `/api/internal/session`, and both the sign-in and the dev proxy derive their target from `MEM2_ADDR` in `.env` instead of a hardcoded `127.0.0.1:8799`. The vestigial `/capture` proxy entry was removed (`/capture` is only an SPA page route since the split).

In the web search panel, the Search mode and Web results toggles now flank the search input, their captions show the selected value (with short `Below`/`Two columns` labels; the full sentences remain the accessible names), and the off option uses the power-off icon. Category chips are centered group-by-group like the collector GUI, the clear button is vertically aligned with the filter fields, and clicking the already-selected domain chip on a document card clears the domain filter in both the web app and the collector GUI.
