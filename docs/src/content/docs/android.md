---
title: Android app
description: Search your memories and capture text, links and voice notes from your phone.
---

The Android app (Android 8+) searches your memories and captures new
ones from your phone. It talks only to the mem2 server you configure.

## Connect

1. Install `mem2-<version>-android.apk` from GitHub Releases.
2. In mem2, create an API key for the phone (**Settings → API keys**,
   shown once).
3. In the app's **Settings**, enter the server address and key, then
   **Test connection & save**.

The key can capture and search but cannot manage other keys, and is
stored encrypted on the device only. The phone must be able to reach
the server — on the same Wi-Fi or via HTTPS (see
[Getting started](/getting-started/)).

## Capture

- **Share** — pick **Save to mem2** in any app's share sheet (or
  **Save selection to mem2** in the selection toolbar). A link inside
  the shared text is filled in automatically.
- **Type or dictate** — the Capture tab takes a note with optional
  title/link/kind. Dictation uses the system speech recognizer:
  on-device when available, cloud only if enabled in Settings.
- **Offline** — captures queue on the device and send automatically
  when the server is reachable, without duplicating.

If mem2 is missing from a share sheet, open the app once in the
profile/space you are sharing from (e.g. Xiaomi Second Space is a
separate profile with its own installs).

## Search

The Search tab offers hybrid, exact-words and meaning modes plus a
kind filter (notes, pages, videos, documents); an empty query lists
latest memories. Tap a result to read it or open the original page.

## Languages & building

The app follows the system language (English, with full Russian).
Building from source uses the repo's Nix shell (`nix develop`, then
`mk ab` / `mk ad` / `mk ar`) — see
[`android/README.md`](https://github.com/x0k/mem2/tree/main/android).
