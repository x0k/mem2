---
title: Android app
description: Search your memories and capture text, links and voice notes from your phone.
---

The mem2 Android app searches your memories and captures new ones
without opening the web app: share text from any app, type a note, or
dictate one. It needs Android 8 or newer, and talks only to the mem2
server you configure — as with the extension and collector, your
server never fetches anything itself.

## Install and connect

1. Download `mem2-<version>-android.apk` from the GitHub Releases page
   and install it (your phone will ask you to allow installs from the
   browser or file manager you open it with).
2. In mem2, go to **Settings → API keys** and create a key for the
   phone — call it e.g. “Android”. Copy it; it is shown only once.
3. In the app, open **Settings**, enter your server address and the
   key, and choose **Test connection & save**.

The key can capture and search, but it cannot manage other keys —
creating and revoking keys always happens in the web app. The key is
stored encrypted on this device only and is never backed up or synced.

Your phone must be able to reach the server: on the same Wi-Fi a
plain address like `http://192.168.1.10:8799` works, but prefer an
HTTPS address (see [Reaching mem2 from another device](/getting-started/))
— over plain HTTP outside your own network, the key and your captures
would travel unencrypted, and the app warns you when that is the case.

## Searching

The **Search** tab is the app's home. Type a query and results arrive
as you type; leave the box empty to list your latest memories. The
mode chips choose the same three searches as the web app — hybrid
(exact words plus meaning), exact words, or meaning only — and the
kind chips filter by source type (notes, pages, videos, documents).
If meaning search is unavailable, the results say so and fall back to
exact words rather than pretending the archive is empty. Tap a result
to read the saved text, see its summary and labels, and open the
original page.

## Capturing

- **Share to mem2** — in any app, use the system share sheet and pick
  **Save to mem2**. The shared text lands in the Capture tab ready to
  save; if it contains a link, the link is filled in for you. Selected
  text can also be saved from the selection toolbar (**Save selection
  to mem2**).
- **Type or dictate** — the **Capture** tab takes a note with an
  optional title and link, plus a kind (note, web page, video,
  document, other). **Dictate** uses your phone's speech recognition:
  on-device when the system offers it (Android 12 and newer), in the
  cloud only if you enable **Allow cloud speech recognition** in
  Settings — dictated audio otherwise never leaves the phone. Your
  keyboard's own microphone key always works too.

Capturing never loses text to a missing server: if mem2 cannot be
reached, the capture waits in an on-device queue (with a counter and
**Retry now** on the Capture tab) and sends automatically once the
server answers. Retried captures are deduplicated by the server, so
nothing is saved twice.

## Languages

The app follows your system language: English by default, with a full
Russian translation. On Android 13 and newer you can also choose the
app's language separately in **Settings → Apps → mem2 → Languages**,
independently of the system language.

## Troubleshooting

- **mem2 is missing from a share sheet** — the app must be installed
  for the profile you are currently using (on Xiaomi, the main space
  and Second Space are separate profiles with separate app installs;
  open mem2 once inside the space you share from, then it appears).
  It also sorts by past sharing, so scroll the app row to the end the
  first time.
- **Captures say “waiting to send”** — the server address is not
  reachable from the phone right now. Check that the phone and server
  are on the same network (or the address, including the port, is
  right), then **Retry now**; queued captures send in order.
- **Dictation says on-device recognition is unavailable** — your
  phone or language has no on-device speech model. Enable cloud
  speech in Settings if you are comfortable with audio going to the
  system speech provider, or use your keyboard's microphone key.

## Building from source

Developers can build the app from this repository instead of
downloading a release: the Nix dev shell provides the pinned JDK,
Gradle and Android SDK 36 (`nix develop`), then `mk ab` builds a
debug APK, `mk ad` installs and launches it, and `mk ar` installs the
optimized release build. See [`android/README.md`](https://github.com/x0k/mem2/tree/main/android)
for details, including release signing.
