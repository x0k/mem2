{
  description = "mem2 — a private, searchable second memory";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-26.11";
    # Task runner for the `mkfile` in this repository. It brings fenix as its own
    # input, but mem2's dev shell and package still use nixpkgs' rustc/cargo:
    # restoring `mk` must not change the toolchain that builds the service.
    mk.url = "github:x0k/mk";
    # Pinned official Rust binaries for the Android JNI build's x86 targets
    # (see `rustAndroidCargo` below). Used additively only: package builds
    # keep nixpkgs' rustc via rustPlatform, exactly as with `mk` above.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Playwright browsers for the component tests (`*.svelte.test.ts` run
    # in real Chromium via Vitest browser mode). The tag must match the
    # npm `playwright` version pinned in pnpm-workspace.yaml — bump both
    # together, or Playwright looks for a browser revision that is not in
    # the patched set this flake provides. `follows` mem2's nixpkgs on
    # purpose: with its own pin, the devshell's LD_LIBRARY_PATH mixed two
    # nixpkgs generations (glibc 2.42 libm vs an alsa-lib built for
    # GLIBC_2.43) and the patched Chromium died at launch. One generation
    # in the shell keeps the browser tests runnable as-is.
    playwright = {
      url = "github:pietdevries94/playwright-web-flake/1.66.0";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      mk,
      rust-overlay,
      playwright,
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
      # (API 36), its build-tools, platform-tools (adb), and the NDK the
      # `urlcanon` JNI library is linked with — no emulator, system images,
      # or CMake. Bump these versions in step with
      # `android/app/build.gradle.kts`.
      androidComposition = pkgs.androidenv.composeAndroidPackages {
        platformVersions = [ "36" ];
        buildToolsVersions = [ "36.0.0" ];
        includeSystemImages = false;
        includeEmulator = false;
        includeNDK = true;
        includeCmake = false;
        useGoogleAPIs = false;
        toolsVersion = null; # legacy `tools/` package; AGP uses cmdline-tools
      };
      androidSdk = androidComposition.androidsdk;

      # The `urlcanon` JNI build's cargo for the x86 emulator ABIs: official
      # 1.99.1 binaries (the same rustc version nixpkgs ships) with the
      # x86_64/i686-linux-android std targets added. nixpkgs cannot provide
      # these (its cargo cannot add std targets, and its x86_android cross
      # sets are broken/absent), so this one derivation comes from
      # rust-overlay; everything else keeps nixpkgs' rustc.
      rustAndroidCargo = "${
        (import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        }).rust-bin.stable."1.99.1".default.override
          {
            targets = [
              "x86_64-linux-android"
              "i686-linux-android"
            ];
          }
      }/bin/cargo";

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
        version = "0.2.3";
        src = webSrc;

        pnpmDeps = pkgs.fetchPnpmDeps {
          inherit (finalAttrs) pname version src;
          pnpm = pkgs.pnpm_12;
          fetcherVersion = 5;
          hash = "sha256-lwKhuktsHL0JfDjpynqSPPyrvr4XNuQCkm/U/1j5JXE=";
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
      # The SPA arrives through `web`. collector-gui/src-tauri is included
      # because Cargo resolves every workspace member's manifest even when
      # building only the server package.
      source = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./server
          ./urlcanon
          ./collector
          ./collector-gui/src-tauri
        ];
      };

      # The nixpkgs cargo hook forces system libraries in configure
      # (AWS_LC_SYS_USE_SYSTEM=1, ZSTD_SYS_USE_PKG_CONFIG=1,
      # LIBSQLITE3_SYS_USE_PKG_CONFIG=1), but this workspace builds the
      # bundled/vendored sources everywhere (rusqlite's `bundled` feature,
      # zstd-sys's vendored copy, aws-lc-sys's cc builder) and the hook's
      # system probing fails in the sandbox. Restore the source builds.
      rustSandboxPreBuild = ''
        unset AWS_LC_SYS_USE_SYSTEM
        unset ZSTD_SYS_USE_PKG_CONFIG
        unset LIBSQLITE3_SYS_USE_PKG_CONFIG
      '';

      # reqwest 0.13's rustls backend verifies through the platform
      # verifier, which finds no CA store in the sandbox; the OIDC
      # client's construction fails the checkPhase without one.
      rustSandboxSslCert = ''
        export SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt
      '';

      mem2 = pkgs.rustPlatform.buildRustPackage {
        pname = "mem2";
        version = "0.2.3";
        # pkgs.rustPlatform is nixpkgs' own toolchain (rustc 1.99), the same one
        # the dev shell uses: no fenix, no rust-overlay, so the two cannot drift.
        src = source;
        postPatch = ''
          mkdir -p web
          cp -r ${web} web/dist
        '';
        cargoLock.lockFile = ./Cargo.lock;
        # Build/test only this package: without -p, cargo builds every
        # workspace member, including mem2-collect-gui, whose Tauri deps
        # (glib-sys & friends) then need GTK/WebKitGTK in this derivation.
        cargoBuildFlags = [
          "-p"
          "mem2"
        ];
        cargoTestFlags = [
          "-p"
          "mem2"
        ];
        preBuild = rustSandboxPreBuild + rustSandboxSslCert;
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

      # The headless collector daemon: same workspace source, no web dist
      # (it posts captures to a server; it serves nothing itself).
      mem2Collect = pkgs.rustPlatform.buildRustPackage {
        pname = "mem2-collect";
        version = "0.2.3";
        src = source;
        cargoLock.lockFile = ./Cargo.lock;
        # Only this package (see the `mem2` derivation).
        cargoBuildFlags = [
          "-p"
          "mem2-collect"
        ];
        cargoTestFlags = [
          "-p"
          "mem2-collect"
        ];
        preBuild = rustSandboxPreBuild + rustSandboxSslCert;
        doCheck = true;
        meta = with lib; {
          description = "mem2-collect: user-hosted collector daemon for mem2 (files, mail and feeds)";
          mainProgram = "mem2-collect";
          license = licenses.mit;
        };
      };

      # The collector GUI frontend: same sandboxed pnpm build as `web`,
      # copied into collector-gui/dist where the Tauri crate embeds it.
      guiSrc = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./package.json
          ./pnpm-lock.yaml
          ./pnpm-workspace.yaml
          ./collector-gui/package.json
          ./collector-gui/vite.config.ts
          ./collector-gui/tsconfig.json
          ./collector-gui/messages
          ./collector-gui/project.inlang/paraglide.config.mjs
          ./collector-gui/project.inlang/settings.json
          ./collector-gui/src
          ./collector-gui/static
          ./ui/package.json
          ./ui/svelte.config.js
          ./ui/tsconfig.json
          ./ui/src
        ];
      };

      guiWeb = pkgs.stdenv.mkDerivation (finalAttrs: {
        pname = "mem2-collector-gui-web";
        version = "0.2.3";
        src = guiSrc;

        pnpmDeps = pkgs.fetchPnpmDeps {
          inherit (finalAttrs) pname version src;
          pnpm = pkgs.pnpm_12;
          fetcherVersion = 5;
          hash = "sha256-PTSLJrQ/zBIZ9u34shse9WwsynUmbNRFxaVgNaknpXE=";
        };

        nativeBuildInputs = [
          pkgs.nodejs_26
          pkgs.pnpmConfigHook
          pkgs.pnpm_12
        ];

        buildPhase = ''
          runHook preBuild
          pnpm --filter mem2-collector-gui run build
          runHook postBuild
        '';

        installPhase = ''
          runHook preInstall
          cp -r collector-gui/dist $out
          runHook postInstall
        '';
      });

      collectorGui = pkgs.rustPlatform.buildRustPackage {
        pname = "mem2-collect-gui";
        version = "0.2.3";
        # Same workspace source as the server (see `source`): Cargo
        # resolves every member, but only mem2-collect-gui is
        # installed below.
        src = source;
        postPatch = ''
          mkdir -p collector-gui
          cp -r ${guiWeb} collector-gui/dist
        '';
        cargoLock.lockFile = ./Cargo.lock;
        # Only this package (see the `mem2` derivation): without -p the
        # install hook would also copy the server/collector binaries.
        cargoBuildFlags = [
          "-p"
          "mem2-collect-gui"
        ];
        # Production webview context: like `tauri build`, enable the
        # crate's custom-protocol feature so generate_context!()
        # embeds/loads the frontend instead of pointing the webview
        # at the Vite dev server (http://localhost:1420 — the white
        # "Could not connect to localhost" screen in plain cargo builds).
        buildFeatures = [ "custom-protocol" ];
        preBuild = rustSandboxPreBuild;
        doCheck = false;
        nativeBuildInputs = [
          pkgs.pkg-config
          pkgs.wrapGAppsHook3
          pkgs.makeWrapper
        ];
        buildInputs = [
          pkgs.gtk3
          pkgs.webkitgtk_4_1
          pkgs.libsoup_3
          pkgs.libayatana-appindicator
        ];
        # cargoBuildFlags above already limits the build to this package;
        # keep only the GUI binary anyway, then add the desktop entry + icon.
        postInstall = ''
          find $out/bin -type f ! -name mem2-collect-gui -delete
          # Runtime environment the GApps hook does not provide here:
          # libayatana-appindicator3 is dlopen'd for the tray icon, and
          # WebKitGTK's sandbox does not work store-side.
          mv $out/bin/mem2-collect-gui $out/bin/.mem2-collect-gui-real
          makeWrapper $out/bin/.mem2-collect-gui-real $out/bin/mem2-collect-gui \
            --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [ pkgs.libayatana-appindicator ]} \
            --set WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS 1 \
            --prefix GI_TYPELIB_PATH : "${lib.getLib pkgs.gtk3}/lib/girepository-1.0:${lib.getLib pkgs.webkitgtk_4_1}/lib/girepository-1.0" \
            --set GSETTINGS_SCHEMA_DIR "${lib.getLib pkgs.glib}/share/glib-2.0/schemas:${lib.getLib pkgs.gtk3}/share/glib-2.0/schemas:${lib.getLib pkgs.webkitgtk_4_1}/share/glib-2.0/schemas"
          mkdir -p $out/share/applications $out/share/icons/hicolor/256x256/apps
          cp collector-gui/src-tauri/icons/128x128@2x.png $out/share/icons/hicolor/256x256/apps/io.github.x0k.mem2-collect.png
          cat > $out/share/applications/io.github.x0k.mem2-collect.desktop <<EOF
          [Desktop Entry]
          Type=Application
          Name=mem2 collect
          Comment=Configure and run the mem2 collector
          Exec=mem2-collect-gui
          Icon=io.github.x0k.mem2-collect
          Terminal=false
          Categories=Utility;Network;
          StartupWMClass=io.github.x0k.mem2-collect
          EOF
        '';
        meta = with lib; {
          description = "mem2-collect desktop GUI (Tauri shell around the collector library)";
          mainProgram = "mem2-collect-gui";
          license = licenses.mit;
        };
      };
    in
    {
      packages.${system} = {
        default = mem2;
        mem2 = mem2;
        web = web;
        mem2-collect = mem2Collect;
        mem2-collect-gui = collectorGui;
      };

      # `meta.mainProgram` already makes `nix run path:.` work; the explicit app is
      # for `nix run path:.#apps.x86_64-linux.default`. (`lib.mkAppMdl` was removed
      # from nixpkgs, so this is written out.)
      apps.${system} = {
        default = {
          type = "app";
          program = "${mem2}/bin/mem2";
          meta = {
            description = "Run the mem2 HTTP service";
          };
        };

        mem2-collect-gui = {
          type = "app";
          program = "${collectorGui}/bin/mem2-collect-gui";
          meta = {
            description = "Run the mem2 collector GUI";
          };
        };

        mem2-collect = {
          type = "app";
          program = "${mem2Collect}/bin/mem2-collect";
          meta = {
            description = "Run the mem2 collector daemon";
          };
        };
      };

      # The NixOS module, plus this flake's packages as the defaults for
      # both services (mkDefault: an explicit `package =` still wins).
      # Importing nix/module.nix directly (plain NixOS, no flake) leaves
      # the package options without defaults, as documented there.
      nixosModules.default =
        {
          lib,
          pkgs,
          ...
        }:
        {
          imports = [ ./nix/module.nix ];
          services.mem2.package = lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.mem2;
          services.mem2-collect.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.mem2-collect;
          services.mem2-collect-gui.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.mem2-collect-gui;
        };

      # The home-manager modules, plus this flake's packages as the
      # defaults (mkDefault: an explicit `package =` still wins).
      # Importing nix/home-module.nix directly (plain home-manager,
      # no flake) leaves the package options without defaults, as
      # documented there.
      homeModules.default =
        {
          lib,
          pkgs,
          ...
        }:
        {
          imports = [ ./nix/home-module.nix ];
          services.mem2.package = lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.mem2;
          services.mem2-collect.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.mem2-collect;
          services.mem2-collect-gui.package =
            lib.mkDefault
              self.packages.${pkgs.stdenv.hostPlatform.system}.mem2-collect-gui;
        };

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
          pkgs.webkitgtk_4_1 # collector-gui: Tauri's Linux webview (WebKitGTK)
          pkgs.gtk3 # collector-gui: Tauri Linux windowing
          pkgs.libsoup_3 # collector-gui: WebKitGTK HTTP stack
          pkgs.libayatana-appindicator # collector-gui: tray icon (dlopen'd by Tauri on Linux)
          pkgs.xz # collector-gui: liblzma.so.5 for the Tauri CLI's native addon
          pkgs.xvfb-run # collector-gui: headless smoke runs of the GUI binary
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
          playwright.packages.${system}.playwright-driver # component tests (Chromium)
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
          # collector-gui: Tauri dlopens libayatana-appindicator3 at
          # runtime for the tray icon, and the Tauri CLI's native addon
          # dlopens liblzma.so.5; make the shell's copies findable.
          export LD_LIBRARY_PATH="${pkgs.libayatana-appindicator}/lib:${lib.getLib pkgs.xz}/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          # android/: the `urlcanon` JNI build
          # (scripts/build-android-urlcanon.sh) builds the x86 emulator
          # ABIs in this shell via the pinned rust-overlay cargo above.
          # The ARM ABIs are built by CI (dtolnay, all targets); locally,
          # point CARGO_AARCH64_LINUX_ANDROID /
          # CARGO_ARMV7_LINUX_ANDROIDEABI at any cargo with those targets
          # installed to build them too.
          export CARGO_X86_64_LINUX_ANDROID="${rustAndroidCargo}"
          export CARGO_I686_LINUX_ANDROID="${rustAndroidCargo}"
          # Component tests: use the flake's patched browsers instead of
          # a CDN download (which cannot run on NixOS — missing system libs).
          # The Playwright input follows this flake's nixpkgs (see the
          # input comment): the shell's LD_LIBRARY_PATH must stay within
          # one nixpkgs generation or the patched Chromium dies at launch
          # mixing glibc versions.
          export PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1
          export PLAYWRIGHT_BROWSERS_PATH="${playwright.packages.${system}.playwright-driver.browsers}"
        '';
      };

      formatter.${system} = pkgs.nixfmt;
    };
}
