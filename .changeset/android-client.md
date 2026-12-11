---
default: minor
---

# Native Android client

A new native Android app (`android/`, Kotlin + Jetpack Compose, minSdk 26 / targetSdk 36) for searching and capturing into your own mem2 server. Search supports hybrid/exact/meaning modes with source-type filters and paging, with the latest memories listed when the query is blank; opening a result shows the saved text and a link to the original page. Capture works by typing, by voice dictation (on-device speech recognition preferred on Android 12+, cloud recognition only as an opt-in setting), from any app's share sheet ("Save to mem2"), and from the text-selection toolbar. Captures made offline wait in an on-device outbox and retry with stable idempotency keys, so a lost response cannot duplicate. The UI is localized in English and Russian, and the API key is stored encrypted with the Android Keystore.

The Nix dev shell now provides the Android toolchain (JDK 21, Gradle, and an `androidenv`-built SDK platform/build-tools 36), and `mk ab` / `mk ad` / `mk ar` build and install debug or signed-release builds. Releases sign the APK in CI from dedicated `MEM2_ANDROID_*` GitHub secrets (separate from the extension CRX key; the `android` job fails the release if they are missing) and attach `mem2-<version>-android.apk` to the GitHub release with checksums. Local release builds without those variables fall back to the debug key for on-device testing only and must never be published.
