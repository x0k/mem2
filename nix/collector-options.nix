# The `services.mem2-collect` option set shared by the NixOS module
# (nix/module.nix, which adds its sandbox/user options on top) and
# the home-manager user-service module (nix/home-daemon.nix): one
# declarative option surface for the collector daemon in both
# front-ends. Only the defaults that are inherently per-front-end
# differ — the flake module that supplies the default package, and
# the state file's default location.
{
  lib,
  stateFileDefault,
  packageModule,
}:
{
  enable = lib.mkEnableOption "mem2-collect, the user-hosted collector daemon (files, mail and feeds into a mem2 server)";

  package = lib.mkOption {
    type = lib.types.package;
    description = ''
      The mem2-collect package to run. The flake's `${packageModule}`
      sets this to `self.packages.''${system}.mem2-collect`
      (mkDefault); importing the module file directly (without the
      flake) leaves it without a default — set it yourself.
    '';
    example = lib.literalExpression "self.packages.\${system}.mem2-collect";
  };

  configFile = lib.mkOption {
    type = with lib.types; nullOr path;
    default = null;
    description = ''
      Path to a mem2-collect.yaml (see
      `collector/mem2-collect.example.yaml`). Exactly one of
      `configFile` and `config` must be set. Secrets stay out of
      the file (`server.token_env`, `password_env`, ... name
      variables; see `environmentFile`). With a hand-written file,
      set an absolute `state_file:` in it — the default would put
      the state file next to the config, which is rarely writable
      for the service user.
    '';
    example = "/etc/mem2-collect.yaml";
  };

  config = lib.mkOption {
    type = with lib.types; nullOr (attrsOf anything);
    default = null;
    description = ''
      mem2-collect configuration as an attribute set, rendered to
      YAML verbatim (see `collector/mem2-collect.example.yaml` for
      the shape, including the `tools.commands` templates for
      external programs — declare those programs with
      `extraPackages`). Rendered by the shared
      nix/collector-config.nix, so the daemon and GUI front-ends
      cannot drift. Exactly one of `configFile` and `config` must
      be set. Unless `config.state_file` is set (absolute),
      `stateFile` below is written in. Relative `path:` values in
      sources resolve against the generated config's directory
      (the Nix store), so use absolute source paths here.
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

  environmentFile = lib.mkOption {
    type = with lib.types; nullOr path;
    default = null;
    description = ''
      `EnvironmentFile=`-style file holding the secrets the config
      names: `MEM2_API_KEY` (or `MEM2_TOKEN`), plus any `*_env`
      variables your sources use (IMAP/YouTube/...). Keep it out
      of the world-readable store, mode `600` (e.g.
      `/run/secrets/mem2-collect.env` filled in by your secret
      manager). Do not put secrets in `config` — they would land
      in the world-readable Nix store.
    '';
    example = "/run/secrets/mem2-collect.env";
  };

  stateFile = lib.mkOption {
    type = lib.types.str;
    default = stateFileDefault;
    description = ''
      Where the collector keeps its scan state (content hashes,
      cursors). Its parent directory is created and made writable
      before start, so keep it in a writable location. Used as
      the generated config's `state_file` when `config` has none;
      with `configFile`, the file itself must point here (or at
      another writable path).
    '';
  };

  extraPackages = lib.mkOption {
    type = with lib.types; listOf package;
    default = [ ];
    description = ''
      Packages put on the collector service's `PATH`: the external
      programs the `tools.commands` templates invoke by bare name
      (yt-dlp, ffmpeg, pdftotext, tesseract, whisper, ...), plus
      any dependencies of custom pre_extract/post_capture scripts.
      Templates may instead use absolute store paths
      (`''${pkgs.yt-dlp}/bin/yt-dlp ...`), in which case the
      package needs no PATH entry.
    '';
    example = lib.literalExpression "[ pkgs.yt-dlp pkgs.ffmpeg ]";
  };
}
