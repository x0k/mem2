---
title: Searching your memories
description: Find saved pages by exact words, by meaning, or both.
---

The search page is mem2's home. Type a query and you get your saved memories,
newest and most relevant first. Clicking a result opens the memory itself,
where you can read the saved text, open the original page, see related
memories, or delete it.

## Three ways to search

- **Text search** matches exact words and phrases. It is good for half-
  remembered sentences, names, code, and quotes — and it works even without
  an AI provider.
- **Semantic search** matches *meaning*, so "how does a brushless motor
  commute" can find a page about Hall sensors even if it never uses the word
  "commute". This needs an AI provider configured on the server.
- **Hybrid search** (the default) combines both and is usually the best
  choice when you are not sure which you need.

Each result tells you which kind of search found it, and shows a short
excerpt around the match. If semantic search is unavailable, hybrid search
falls back to text search and says so — you will never mistake a fallback for
an empty archive.

## Narrowing results

Filters sit next to the search box:

- **Source** — pages, videos, notes, and other kinds you captured;
- **Domain** — one website, such as `example.org`;
- **Since / Until** — a date range;
- **Categories** — the automatic labels described below. Clicking a label on
  a result applies it as a filter.

With no query at all, the page simply lists your latest memories.

## Selecting and deleting many at once

Clicking a card toggles its selection — click the title to open the memory
instead. While nothing is selected, cards show no checkbox; as soon as one
is selected, checkboxes appear on every card (replacing the source-type
icon), and they disappear again when the selection is cleared. The toolbar
above the list shows how many are selected, a select-all checkbox, and an
**Actions** menu on the right. Select-all picks every memory matching
the current search and filters — not just the cards scrolled into view — and
the server resolves that set when you delete, so a big result set does not
need paging through first. Unchecking a card after select-all keeps just that
memory out of the deletion. Use it to clean up after a bad import — filter to
the offending kind first (for example, videos from a channel), select all,
and choose **Delete selected** after confirming against the server's match
count. With no query and no filters, select-all means your whole archive.
Deleting is permanent and also removes the memory's derived rows (chunks,
vectors, text index).

## Web results (Discover)

If your server has an AI provider configured, the same search box can also
search the web — in the web app and in the desktop app alike. Web results
appear separately and are **not saved** — they exist only for that search.
If one is worth keeping, press its **Capture** button and it becomes an
ordinary memory.

## Labels

In the background, mem2 adds a few plain labels to each saved page: its broad
topic (such as technology or science), whether it is likely to stay useful or
is ephemeral, and its language. You will see them as small chips on results.
They are only a help for filtering and for retention rules — there is nothing
to configure, and captures made without an AI provider simply have no labels.

## Related memories

Open any memory and scroll down: **Related memories** lists saved items with
similar meaning, based on the meaning-based search data already stored. No
new web requests are involved, and it works even for older memories whose
full text has been retired (see [Retention](/retention/)).
