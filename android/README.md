# mem2 Android client

Native Kotlin + Jetpack Compose client for a self-hosted mem2 server:
search your memories, and capture text by typing, dictating, or
sharing from any app ("Save to mem2" in the share sheet, or
"Save selection to mem2" in the text-selection toolbar).

Design constraints, in order:

- **Small.** No native code, no HTTP/JSON libraries beyond coroutines
  and kotlinx-serialization; release builds shrink code and resources.
- **Fast.** Single activity, platform `HttpURLConnection`, lazy lists.
- **Private.** The API key is encrypted with an AndroidKeyStore key
  and never backed up. Voice dictation prefers the on-device speech
  recognizer (API 31+ when available); cloud recognition is opt-in
  in Settings. Captures that cannot reach the server wait in an
  on-device outbox and retry — a lost response cannot duplicate,
  thanks to per-capture `Idempotency-Key`s.

## Versions

| Setting | Value | Why |
|---|---|---|
| `minSdk` | 26 (Android 8) | ~99% of devices; native notification channels/adaptive icons/`java.time`, no desugaring |
| `targetSdk` / `compileSdk` | 36 (Android 16) | Google Play floor for new apps since 31 Aug 2026 |
| Voice | `SpeechRecognizer` | On-device factory is API 31 (`isOnDeviceRecognitionAvailable` gate); cloud fallback only if enabled |

## Building

With the repo's Nix dev shell (JDK 21 + Android SDK platform 36 /
build-tools 36.0.0, via `androidenv` in `flake.nix`):

```sh
nix develop   # or: direnv allow, if you use direnv
mk ab         # assembleDebug (APK in android/app/build/outputs/apk/debug/)
mk ad         # installDebug + launch on the connected device/emulator
cd android
./gradlew testDebugUnitTest    # JVM unit tests
./gradlew assembleRelease      # shrunk release APK (sign before publishing)
```

Debug builds use the applicationId suffix `.debug` (label
"mem2 debug"), so `mk ad` installs alongside the published app
instead of failing with `INSTALL_FAILED_UPDATE_INCOMPATIBLE`
(the debug and release keys differ); the two installs keep
separate settings, tokens and outboxes.

Gradle is pinned by the flake (`pkgs.gradle`, currently 8.14.8), and
`mk ab`/`mk ad` use it directly — no Gradle distribution is downloaded
in the dev shell. The committed wrapper pins the same version for
non-Nix use (`./gradlew`, one-time distribution download). Maven
dependencies still come from Google/Maven Central on first build.
The SDK in the dev shell is read-only: to change SDK platforms, edit
`platformVersions` / `buildToolsVersions` in `flake.nix` (and
`compileSdk` here) together rather than running `sdkmanager` installs.

Without Nix you need JDK 17+ and an Android SDK with platform 36 and
build-tools 36.0.0 (`ANDROID_HOME` or `android/local.properties`).

`testDebugUnitTest` also runs in CI on every PR and on `main`
(`.github/workflows/android.yml`). It installs the SDK platform only:
unit tests compile the app but never package it, so no jniLibs merge
happens — and with it no cargo with the Android targets, no NDK and no
signing secrets. `liburlcanon.so` is not built for them either, which is
why `UrlCanonTest` asserts the raw-text fallback.

## Release signing

Release builds are signed from the environment, never from a committed
keystore:

- `MEM2_ANDROID_KEYSTORE_PATH` — path to the release `.jks`/PKCS12 file
- `MEM2_ANDROID_KEY_ALIAS`, `MEM2_ANDROID_STORE_PASSWORD`,
  `MEM2_ANDROID_KEY_PASSWORD`

CI (`.github/workflows/release.yml`, `android` job) decodes the
`MEM2_ANDROID_KEYSTORE_BASE64` GitHub secret to a temp file, sets the
variables above, builds, and verifies the APK signature with
`apksigner`. The release job fails if any secret is missing. Generate
the keystore once (`keytool -genkeypair`, long validity), keep an
offline backup of it and its passwords — the signing certificate is
the app's permanent identity for updates — and never publish the
debug-signed fallback build used locally by `mk ar`.

## First run

1. In the web app: **Settings → API keys**, create a key (e.g.
   "Android") — it is shown once.
2. In the app: **Settings**, enter your server address and paste the
   key, then **Test connection & save**.
3. Use Android's share sheet anywhere → **Save to mem2**; or open
   **Capture** and type/dictate.

Prefer an HTTPS server address (reverse proxy / tailnet name).
Plain HTTP is accepted for LAN/localhost addresses with a warning,
because the API key would travel unencrypted elsewhere.
