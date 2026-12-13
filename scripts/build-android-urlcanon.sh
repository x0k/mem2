#!/usr/bin/env bash
# Builds the Android `liburlcanon.so` files the app packages from
# `android/app/src/main/jniLibs/<abi>/` (gitignored build outputs). The
# Gradle `buildUrlcanonLibs` task runs this automatically before the JNI
# libs are merged; run it by hand to rebuild after changing the `urlcanon`
# crate (its JNI surface is behind the `jni` feature).
#
# Prerequisites:
#   - an NDK: `sdkmanager "ndk;27.2.12479018"` (or ANDROID_NDK_HOME pointing
#     at an extracted NDK). The flake dev shell ships one (includeNDK).
#   - a cargo with the target's std installed, per target, in this order:
#       1. $CARGO_<TRIPLE> env vars (the flake dev shell exports a pinned
#          rust-overlay cargo for the x86 emulator ABIs; export any
#          cargo-with-targets path for the ARM ones to build them locally)
#       2. plain `cargo` on PATH (CI's dtolnay toolchain has all four)
#     An ABI whose cargo lacks the target std is skipped with a warning
#     (the APK then simply lacks that ABI); if no ABI builds, this fails.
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

built=0
for abi in arm64-v8a armeabi-v7a x86_64 x86; do
  triple="${targets[$abi]}"
  clang="${prebuilt}bin/${clang_prefix[$abi]}${api}-clang"
  if [ ! -f "$clang" ]; then
    echo "error: linker not found: $clang" >&2
    exit 1
  fi
  upper="$(echo "$triple" | tr 'a-z-' 'A-Z_')"
  cargo_var="CARGO_${upper}"
  cargo_bin="${!cargo_var:-cargo}"
  # Skip ABIs whose cargo has no std for the target (e.g. the ARM triples
  # under the nix dev shell, which only wires the x86 cargos): the APK
  # then lacks that ABI instead of failing the whole build. The rustc to
  # ask is the cargo's sibling when there is one (rustup / rust-overlay /
  # dtolnay layouts), else the `rustc` on PATH (nixpkgs' cargo is a
  # wrapper with no sibling rustc, but its sysroot is the one consulted).
  rustc_bin="$(dirname "$cargo_bin")/rustc"
  [ -x "$rustc_bin" ] || rustc_bin="$(command -v rustc || true)"
  if [ -x "$rustc_bin" ]; then
    sysroot="$("$rustc_bin" --print sysroot 2>/dev/null || true)"
    if [ -n "$sysroot" ] && [ ! -d "$sysroot/lib/rustlib/$triple/lib" ]; then
      echo "warning: skipping $abi ($triple): $cargo_bin has no std for it" >&2
      continue
    fi
  fi
  env_name="CARGO_TARGET_${upper}_LINKER"
  echo "building $abi ($triple) with $clang via $cargo_bin"
  # The NDK's per-ABI clang wrappers exec `clang-<major>` by bare name, so
  # the NDK bin directory has to be on PATH for the link to find it. Pin
  # RUSTC to this cargo's sibling rustc: cargo otherwise finds `rustc` on
  # PATH first — in the nix dev shell that's nixpkgs' host rustc, whose
  # sysroot has no Android std and every target build fails to find core.
  build_env=("$env_name=$clang" "PATH=${prebuilt}bin:$PATH")
  if [ -x "$rustc_bin" ]; then
    build_env+=("RUSTC=$rustc_bin")
  fi
  env "${build_env[@]}" "$cargo_bin" build --manifest-path "$root/Cargo.toml" \
    -p urlcanon --target "$triple" --release --features jni
  dest="$root/android/app/src/main/jniLibs/$abi"
  mkdir -p "$dest"
  cp "$root/target/$triple/release/liburlcanon.so" "$dest/liburlcanon.so"
  if [ -x "${prebuilt}bin/llvm-strip" ]; then
    "${prebuilt}bin/llvm-strip" "$dest/liburlcanon.so"
  fi
  built=$((built + 1))
done

if [ "$built" -eq 0 ]; then
  echo "error: no ABI could be built (see prerequisites in this script's header)" >&2
  exit 1
fi
echo "done: built $built ABI(s) into android/app/src/main/jniLibs/"
