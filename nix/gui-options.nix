# The `services.mem2-collect-gui` option set shared by the
# home-manager module (nix/home-gui.nix) and the NixOS module
# (nix/module.nix): one declarative option surface for the desktop
# GUI in both front-ends. Only the defaults that are inherently
# per-front-end differ — the flake module that supplies the default
# package, and the state file's default location (the GUI runs as
# the invoking user in both, hence the `~/` default on NixOS).
{
  lib,
  stateFileDefault,
  packageModule,
}:
{
  enable = lib.mkEnableOption "mem2-collect-gui, the mem2 desktop app (search/capture plus the collector UI)";

  package = lib.mkOption {
    type = lib.types.package;
    description = ''
      The mem2-collect-gui package to install. The flake's
      `${packageModule}` sets this to
      `self.packages.''${system}.mem2-collect-gui` (mkDefault);
      importing the module file directly (without the flake)
      leaves it without a default — set it yourself.
    '';
    example = lib.literalExpression "self.packages.\${system}.mem2-collect-gui";
  };

  config = lib.mkOption {
    type = with lib.types; nullOr (attrsOf anything);
    default = null;
    description = ''
      mem2-collect configuration as an attribute set, rendered to
      YAML verbatim (see `collector/mem2-collect.example.yaml` for
      the shape, including the `tools.commands` templates for
      external programs — declare those programs with
      `extraPackages`). Same option as
      `services.mem2-collect.config` for the daemon, rendered by
      the same shared helper (nix/collector-config.nix). At most
      one of `configFile` and `config` must be set. When set, the
      generated file is what the GUI reads (pinned via
      `MEM2_COLLECT_CONFIG`) and the GUI is launched with
      `--read-only-config`, so its config editors are disabled:
      change sources, tools or the server URL here and rebuild,
      not in the app. Unless `config.state_file` is set
      (absolute, or `~/`-relative), `stateFile` below is written
      in. Secrets stay out of `config` — name environment
      variables (`server.token_env`, `password_env`, ...) and
      provide them at launch (see `apiKeyFile` for the server API
      key); they would otherwise land in the world-readable Nix
      store.
    '';
    example = lib.literalExpression ''
      {
        server.url = "http://127.0.0.1:8799";
        server.token_env = "MEM2_API_KEY";
        sources = [
          {
            name = "inbox";
            type = "folder";
            path = "/home/you/inbox";
          }
        ];
      }
    '';
  };

  configFile = lib.mkOption {
    type = with lib.types; nullOr path;
    default = null;
    description = ''
      Path to a mem2-collect.yaml (see
      `collector/mem2-collect.example.yaml`). When set, it is what
      the GUI reads (pinned via `MEM2_COLLECT_CONFIG`) and the GUI
      is launched `--read-only-config`, exactly like a generated
      `config`. At most one of `configFile` and `config` must be
      set. Secrets stay out of the file (`server.token_env`,
      `password_env`, ... name variables). With a hand-written
      file, set an absolute (or `~/`-relative) `state_file:` in
      it if the collector's default (next to the config) is not
      where you want the state.
    '';
    example = "/home/you/mem2-collect.yaml";
  };

  stateFile = lib.mkOption {
    type = lib.types.str;
    default = stateFileDefault;
    description = ''
      Where the collector keeps its scan state (content hashes,
      cursors). Used as the generated config's `state_file` when
      `config` has none; with `configFile`, the file itself must
      point here (or at another writable path). A `~/`-relative
      path expands against the invoking user's home directory.
    '';
  };

  extraPackages = lib.mkOption {
    type = with lib.types; listOf package;
    default = [ ];
    description = ''
      Packages put on the GUI's `PATH` by the wrapper: the
      external programs the `tools.commands` templates invoke by
      bare name (yt-dlp, ffmpeg, pdftotext, tesseract, whisper,
      ...), plus any dependencies of custom
      pre_extract/post_capture scripts. Templates may instead use
      absolute store paths (`''${pkgs.yt-dlp}/bin/yt-dlp ...`), in
      which case the package needs no PATH entry. (Same option as
      `services.mem2-collect.extraPackages` for the daemon.)
    '';
    example = lib.literalExpression "[ pkgs.yt-dlp pkgs.ffmpeg ]";
  };

  apiKeyFile = lib.mkOption {
    type = with lib.types; nullOr path;
    default = null;
    description = ''
      Path to a file holding the mem2 server API key (the bare
      key, no `MEM2_API_KEY=` prefix), e.g. an agenix/sops secret
      at `/run/agenix/mem2-api-key`. When the file is readable at
      launch, the wrapper exports its contents as `MEM2_API_KEY`
      (combined with `server.token_env = "MEM2_API_KEY"` in
      `config`, the key resolves before the OS keyring, so
      rotating it needs a switch, not a rebuild). The readability
      guard keeps launches working (keyring fallback) before the
      secret is deployed. Keep the file's permissions to your
      secret manager's convention.
    '';
    example = "/run/agenix/mem2-api-key";
  };

  quitOnClose = lib.mkOption {
    type = lib.types.bool;
    default = false;
    description = ''
      Launch with `--quit-on-close`: plain foreground app with no
      tray — closing the window drains polling and exits instead
      of hiding to the tray and polling in the background.
    '';
  };

  disableAutomaticUpdates = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = ''
      Launch with `--disable-automatic-updates`: skip the automatic
      startup GitHub Releases check. A Nix-installed GUI gets its
      versions through the flake lock, not the app updater; a
      manual check from Settings remains available.
    '';
  };
}
