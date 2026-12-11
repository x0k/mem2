---
title: Settings, accounts and API keys
description: Signing in, creating keys for the extension and scripts, and the few server options worth knowing.
---

## Signing in

By default mem2 uses one shared sign-in token (`MEM2_TOKEN`, chosen when you
first run the server). Paste it on the Account page to sign in; your browser
then stays signed in unless it is idle for 12 hours or 30 days pass, and
signing out is one click. Changing the token on the server signs every browser out — just sign
in again with the new one.

Some instances are instead set up by their administrator to sign in through
an identity provider (OIDC, such as Authelia) or through a trusted reverse
proxy. If yours works that way, the Account page says so and there is no
token to enter. Everything below works the same either way.

## API keys

The browser extension and scripts cannot (and should not) use your sign-in
token. Instead, create an API key for each:

1. Go to **Settings → API keys** on the Account page.
2. Give the key a name (for example, "browser extension") and create it.
3. Copy the key immediately — it is shown only once. Then paste it into the
   extension's connection settings, or into your scripts.

A key can capture and search. It cannot create, list, or revoke other keys,
so a leaked key cannot lock you out of key management. If a key is lost,
revoke it (revocation takes effect immediately) and create a new one. The
list keeps revoked keys so you can see what was used and when.

## Server options you are likely to touch

Most people change nothing beyond these. They live in the `.env` file (or the
Docker/NixOS settings from [Getting started](/getting-started/)); the
commented `.env.example` in the repository explains every option for anyone
who wants to tune further.

| Option | What it does |
| --- | --- |
| `MEM2_TOKEN` | Your sign-in token. Required unless your instance uses OIDC or a trusted proxy. |
| `OPENAI_API_KEY` | Enables meaning-based search, summaries, web results, and smarter capture decisions. Leave unset to keep everything local. |
| `OPENAI_BASE_URL` | Where those AI calls go. Use your provider's OpenAI-compatible address. |
| `EMBED_MODEL` / `EMBED_DIM` | The meaning-search model. Fixed for the life of an archive: changing it means starting a fresh archive. |
| `MEM2_TITLE` | The name shown in the web app's header and browser tab. |

Everything else — database choice, timeouts, chunk sizes — has a sensible
default and can stay untouched.
