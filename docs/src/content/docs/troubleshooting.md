---
title: Troubleshooting
description: Common problems and what to check first.
---

## I cannot sign in

Check that you are pasting the current `MEM2_TOKEN` exactly. If the token was
changed on the server, every browser is signed out at once — that is expected,
and signing in again with the new token fixes it.

If your instance uses a sign-in provider (OIDC) instead of a token, the token
field is ignored; use **Sign in with OIDC** on the Account page.

Signing in also requires a secure address: `http://localhost` counts, but a
plain-HTTP address on your network will not keep you signed in. Put mem2
behind an HTTPS proxy for that case (see
[Getting started](/getting-started/)).

## The extension says it is not connected

Open the extension's **Settings → Connection** and use **Test connection**.
Usually one of these is wrong:

- the server address (use the base address only, such as
  `http://127.0.0.1:8799` or `https://mem.example` — no path at the end);
- the API key. Keys can be revoked, and a revoked key stops capture until you
  save a new one. Create a fresh key under **Settings → API keys** in mem2.

A plain-HTTP address for a remote server is also worth double-checking: your
key and captures would travel unencrypted, so prefer HTTPS.

Captures made while the server was unreachable are not lost — they wait in
the extension and send automatically once it is back.

## A page was not captured automatically

Automatic capture is deliberately picky. Click the extension icon on the page
to see why this one was skipped. The common reasons:

- it is a feed, dashboard, search results page, or login screen — automatic
  capture only keeps article-like pages, plus videos with transcripts;
- the site is on your **Never capture** list;
- you visited the same page moments ago, which counts as the same visit;
- it is a browser-internal page (`chrome://…`), which the extension cannot
  read at all.

None of this affects manual capture: **Capture now** in the popup,
right-click → **Save page to mem2**, or `Ctrl+Shift+M` saves any readable
page on demand.

## Search by meaning finds nothing

Meaning-based search needs an AI provider. If the server was started without
`OPENAI_API_KEY`, or the provider is unreachable, mem2 says the search is
degraded and falls back to exact-word search. Check the key and
`OPENAI_BASE_URL` in the server's `.env`, then restart mem2.

A brand-new capture can also take a moment before meaning-based search finds
it, while it is being processed in the background. Exact-word search usually
sees it immediately.

## A memory's text is gone

That is [retention](/retention/) at work: older memories retire their full
text and keep only a summary and meaning-based search data. The memory is
still there and still findable by meaning. To restore the full text, visit
the original page and capture it again.

## A video saved without a transcript

The video probably has no captions. mem2 still saves its title, channel, and
description, and the extension popup says `no transcript` so you are not
guessing.

## mem2 will not start after a change

The usual culprits, in order:

1. `MEM2_TOKEN` is missing or empty (token sign-in needs it).
2. `EMBED_MODEL` or `EMBED_DIM` no longer matches the archive. The model is
   fixed for the life of an archive — restore the previous settings, or
   start over with a fresh, empty archive.
3. The database was written by a newer mem2 than the one you are running.
   Use the newer version, or restore your pre-upgrade backup (see
   [Backup, upgrades and moving](/backup/)).

The startup messages name the exact problem; server logs never include your
token or API key.
