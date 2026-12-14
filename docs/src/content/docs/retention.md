---
title: "Retention: what happens to older memories"
description: How mem2 keeps your archive small, how to keep full text, and how to forget a page for good.
---

Saving everything at full length forever makes an archive grow without
bound. mem2 therefore has a simple lifecycle for each memory, moving in one
direction only:

- **Full** — the complete text is stored. Exact-word search and
  meaning-based search both find it.
- **Semantic only** — the text is dropped, but a one-line summary and the
  meaning-based search data remain. You can still find the memory by meaning
  and recognise it from its title and summary, but exact-word search no
  longer finds its contents, and the original text cannot be brought back.
  Capturing the page again saves its current text as a fresh full copy.
- **Stub** — only the title, address, and summary remain. Nothing about the
  content is searchable any more.

## The default rule

Out of the box, a memory stays **full** for seven days after it was last
captured. After that it becomes **semantic only**, unless it is visited again
first — re-capturing a page makes it recent again. A memory is never reduced
unless it has both a summary and complete meaning-based search data, so it
never becomes unfindable by accident. If those are missing (for example, no
AI provider is configured), the text is simply kept and the check retried
later.

## Changing the rules

The **Retention** page in the web app shows these rules as a small diagram
you can edit: checks such as a site's domain, the source type, a category
label, how many times a page was captured, or its age lead to outcomes —
keep the full text for now and check again later, keep it at full text
permanently (a Settle document node set to Full text), retire the text, or
remove the memory entirely. For example, you might keep pages from one
important domain at full text indefinitely, retire ephemeral pages after a
day, and remove a noisy feed right away.

Two things to be careful about:

- Retiring text (to semantic only or stub) is **irreversible**. The only way
  back to full text is capturing the page again.
- A **Remove document** outcome deletes the memory completely and
  permanently, including its summary and search data. That is the deliberate
  "forget this" button — use it only where you mean it.

If you would rather not think about any of this, leave the defaults alone.
**Reset to default** on the Retention page restores them at any time.

One exception: records mem2 keeps for itself — such as your browser
extension's settings backup — are never retired or removed by these rules.

## Forgetting things by hand

You do not need retention rules to forget: open any memory and choose
**Delete memory**, or use **Delete all memories** in the danger zone on the
Account page. Both are permanent and cannot be undone.
