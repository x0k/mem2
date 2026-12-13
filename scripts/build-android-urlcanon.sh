#!/usr/bin/env bash
# Builds the Android `liburlcanon.so` files the app packages from
# `android/app/src/main/jniLibs/<abi>/`. Run this after changing the
# `urlcanon` crate (its JNI surface is behind the `jni` feature) and commit
# the refreshed libraries: CI packages the committed .so files as-is.
#
# Prerequisites:
#   - an NDK: `sdkmanager "ndk;27.2.12479018"` (or ANDROID_NDK_HOME pointing
#     at an extracted NDK). The nix dev shell's androidSDK deliberately ships
#     no NDK, so `mk ab` never needs one — it packages the committed .so.
#   - a cargo with the Android std targets installed, e.g.
#     `rustup target add aarch64-linux-android armv7-linux-androideabi
#     i686-linux-android x86_64-linux-android` (the nix-shell cargo cannot
#     add targets, so use a rustup cargo for this script).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
api=26 # keep in sync with minSdk in android/app/build.gradle.kts

ndk="${ANDROID_NDK_HOME:-}"
if [ -z "$ndk" ] && [ -n "${ANDROID_HOME:-}" ]; then
  ndk="$(ls -d "$ANDROID_HOME"/ndk/*/ 2>/dev/null | sort -V | tail -1 || true)"
  ndk="${ndk%/}"
fi
if [ -z "$ndk" ] || [ ! -d "$ndk/toolchains/llvm" ]; then
  echo "error: no NDK found (set ANDROID_NDK_HOME, or install one under \$ANDROID_HOME/ndk)" >&2
  exit 1
fi
prebuilt="$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/ | head -1)"
echo "NDK: $ndk"

# Android ABI -> (cargo target, NDK clang prefix). The 32-bit ARM clang is
# named armv7a-*, unlike its cargo target.
declare -A targets=(
  [arm64-v8a]=aarch64-linux-android
  [armeabi-v7a]=armv7-linux-androideabi
  [x86_64]=x86_64-linux-android
  [x86]=i686-linux-android
)
declare -A clang_prefix=(
  [arm64-v8a]=aarch64-linux-android
  [armeabi-v7a]=armv7a-linux-androideabi
  [x86_64]=x86_64-linux-android
  [x86]=i686-linux-android
)

for abi in arm64-v8a armeabi-v7a x86_64 x86; do
  triple="${targets[$abi]}"
  clang="${prebuilt}bin/${clang_prefix[$abi]}${api}-clang"
  if [ ! -f "$clang" ]; then
    echo "error: linker not found: $clang" >&2
    exit 1
  fi
  env_name="CARGO_TARGET_$(echo "$triple" | tr 'a-z-' 'A-Z_')_LINKER"
  echo "building $abi ($triple) with $clang"
  # The NDK's per-ABI clang wrappers exec `clang-<major>` by bare name, so
  # the NDK bin directory has to be on PATH for the link to find it.
  env "$env_name=$clang" PATH="${prebuilt}bin:$PATH" cargo build --manifest-path "$root/Cargo.toml" \
    -p urlcanon --target "$triple" --release --features jni
  dest="$root/android/app/src/main/jniLibs/$abi"
  mkdir -p "$dest"
  cp "$root/target/$triple/release/liburlcanon.so" "$dest/liburlcanon.so"
  if [ -x "${prebuilt}bin/llvm-strip" ]; then
    "${prebuilt}bin/llvm-strip" "$dest/liburlcanon.so"
  fi
done

echo "done: libraries in android/app/src/main/jniLibs/ — commit them."
