{
  description = "mem2 — a private, searchable second memory";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-26.11";
    # Task runner for the `mkfile` in this repository. It brings fenix as its own
    # input, but mem2's dev shell and package still use nixpkgs' rustc/cargo:
    # restoring `mk` must not change the toolchain that builds the service.
    mk.url = "github:x0k/mk";
  };

  outputs =
    {
      self,
      nixpkgs,
      mk,
    }:
    let
      system = "x86_64-linux";
      # `android_sdk.accept_license` gates the Android SDK components used
      # by the `android/` client in the dev shell below; those components
      # are the only unfree packages used, hence `allowUnfree`.
      pkgs = import nixpkgs {
        inherit system;
        config = {
          android_sdk.accept_license = true;
          allowUnfree = true;
        };
      };
      lib = pkgs.lib;

      # Android SDK for the `android/` client: the compile/target SDK
      # (API 36), its build-tools, and platform-tools (adb) — no emulator,
      # system images, NDK, or CMake, since the app ships no native code.
      # Bump these versions in step with `android/app/build.gradle.kts`.
      androidComposition = pkgs.androidenv.composeAndroidPackages {
        platformVersions = [ "36" ];
        buildToolsVersions = [ "36.0.0" ];
        includeSystemImages = false;
        includeEmulator = false;
        includeNDK = false;
        includeCmake = false;
        useGoogleAPIs = false;
        toolsVersion = null; # legacy `tools/` package; AGP uses cmdline-tools
      };
      androidSdk = androidComposition.androidsdk;

      # The SPA is a pnpm workspace package. Build it in the sandbox, then copy
      # the result into the workspace root where `server/build.rs` embeds it.
      webSrc = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./package.json
          ./pnpm-lock.yaml
          ./pnpm-workspace.yaml
          ./web/package.json
          ./web/tsconfig.json
          ./web/vite.config.ts
          ./web/src
          ./web/messages
          ./web/project.inlang/paraglide.config.mjs
          ./web/project.inlang/settings.json
          ./ui/package.json
          ./ui/svelte.config.js
          ./ui/tsconfig.json
          ./ui/src
        ];
      };

      web = pkgs.stdenv.mkDerivation (finalAttrs: {
        pname = "mem2-web";
        version = "0.1.1";
        src = webSrc;

        pnpmDeps = pkgs.fetchPnpmDeps {
          inherit (finalAttrs) pname version src;
          pnpm = pkgs.pnpm_12;
          fetcherVersion = 5;
          hash = "sha256-4zIlk5AXQFpaQ/CL0ty1H9nQDtFLlMP/yMFbmpo67HQ=";
        };

        nativeBuildInputs = [
          pkgs.nodejs_26
          pkgs.pnpmConfigHook
          pkgs.pnpm_12
        ];

        buildPhase = ''
          runHook preBuild
          pnpm --filter mem2-web run build
          runHook postBuild
        '';

        installPhase = ''
          runHook preInstall
          cp -r web/dist $out
          runHook postInstall
        '';
      });

      # Only the Rust workspace belongs in the build source: data/ holds local
      # databases and target/ is build output. The crate itself is under server/.
      # The SPA arrives through `web`.
      source = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./server
          ./urlcanon
          ./collector
        ];
      };

      mem2 = pkgs.rustPlatform.buildRustPackage {
        pname = "mem2";
        version = "0.1.1";
        # pkgs.rustPlatform is nixpkgs' own toolchain (rustc 1.99), the same one
        # the dev shell uses: no fenix, no rust-overlay, so the two cannot drift.
        src = source;
        postPatch = ''
          mkdir -p web
          cp -r ${web} web/dist
        '';
        cargoLock.lockFile = ./Cargo.lock;
        # The nixpkgs cargo hook forces system libraries in configure
        # (AWS_LC_SYS_USE_SYSTEM=1, ZSTD_SYS_USE_PKG_CONFIG=1,
        # LIBSQLITE3_SYS_USE_PKG_CONFIG=1), but this workspace builds the
        # bundled/vendored sources everywhere (rusqlite's `bundled` feature,
        # zstd-sys's vendored copy, aws-lc-sys's cc builder) and the hook's
        # system probing fails in the sandbox. Restore the source builds.
        preBuild = ''
          unset AWS_LC_SYS_USE_SYSTEM
          unset ZSTD_SYS_USE_PKG_CONFIG
          unset LIBSQLITE3_SYS_USE_PKG_CONFIG
          # reqwest 0.13's rustls backend verifies through the platform
          # verifier, which finds no CA store in the sandbox; the OIDC
          # client's construction fails the checkPhase without one.
          export SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt
        '';
        # Tests are offline by construction (temporary SQLite files, a fake
        # embedder); tests/e2e.rs only reaches a real endpoint when
        # MEM2_E2E_EMBEDDINGS=1 is set explicitly.
        doCheck = true;
        meta = with lib; {
          description = "mem2: a private, searchable archive of what you read";
          mainProgram = "mem2";
          license = licenses.mit;
        };
      };
    in
    {
      packages.${system} = {
        default = mem2;
        mem2 = mem2;
        web = web;
      };

      # `meta.mainProgram` already makes `nix run path:.` work; the explicit app is
      # for `nix run path:.#apps.x86_64-linux.default`. (`lib.mkAppMdl` was removed
      # from nixpkgs, so this is written out.)
      apps.${system}.default = {
        type = "app";
        program = "${mem2}/bin/mem2";
        meta = {
          description = "Run the mem2 HTTP service";
        };
      };

      nixosModules.default = import ./nix/module.nix;

      devShells.${system}.default = pkgs.mkShell {
        packages = [
          # The service: Rust + a C toolchain for the bundled SQLite and the
          # vendored sqlite-vec amalgamation. The toolchain is nixpkgs' own
          # rustc/cargo (1.99) on purpose — no fenix, no rust-overlay — so the
          # dev shell and buildRustPackage cannot drift apart. Edition 2024 is
          # supported by it.
          pkgs.cargo
          pkgs.rustc
          pkgs.rustfmt
          pkgs.clippy
          pkgs.rust-analyzer
          pkgs.lld # wasm-ld for the extension's generated `urlcanon.wasm`
          pkgs.gcc
          pkgs.pkg-config
          pkgs.sqlite # sqlite3 CLI: .backup, ad-hoc queries against data/mem2.db

          pkgs.curl # the capture/search smoke test
          pkgs.jq
          pkgs.git
          pkgs.jdk21 # the `android/` client's Kotlin/Android toolchain
          pkgs.gradle # pinned Gradle for `android/` — `mk ab`/`mk ad` use it, so no wrapper distribution is downloaded
          androidSdk
          androidComposition.platform-tools
          pkgs.openssl # `openssl genrsa` for the extension's CRX signing key
          pkgs.nodejs_26 # `pnpm --filter mem2-web|mem2-docs run dev/check/build`
          pkgs.pnpm_12
          pkgs.knope # `knope check`, `knope prepare`, `knope tag`
          mk.packages.${system}.default
        ];

        # Android client (`android/`): AGP finds the SDK via ANDROID_HOME,
        # so no `local.properties` is needed in the dev shell.
        JAVA_HOME = pkgs.jdk21.home;
        ANDROID_HOME = "${androidSdk}/libexec/android-sdk";
        ANDROID_SDK_ROOT = "${androidSdk}/libexec/android-sdk";

        # `mk <task>` reads `mkfile`; completion is a nice extra that costs one
        # process substitution. Guarded because a non-bash shell has no `source <()`.
        shellHook = ''
          if [ -n "''${BASH_VERSION:-}" ]; then
            source <(COMPLETE=bash mk) 2>/dev/null || true
          fi
        '';
      };

      formatter.${system} = pkgs.nixfmt;
    };
}
