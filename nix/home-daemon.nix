# Home-manager user-service module for the mem2-collect daemon: the
# counterpart of the NixOS `services.mem2-collect` service
# (nix/module.nix) for a per-user install. Same declarative `config`
# option, rendered by the shared nix/collector-config.nix; runs as a
# systemd user service, so there is no dynamic user or sandbox path
# list — the daemon runs with the user's own permissions and reads
# whatever the config's sources point at. The option set itself is
# shared with the NixOS module via nix/collector-options.nix.
#
# Do not enable this and `services.mem2-collect-gui` against the same
# config/state: the daemon and the GUI's embedded collector are two
# front-ends to the same collector, meant as alternatives (the GUI
# for testing sources by hand, the daemon for unattended polling).
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2-collect;

  collectConfigFile = import ./collector-config.nix {
    inherit pkgs lib;
    config = cfg.config;
    configFile = cfg.configFile;
    stateFile = cfg.stateFile;
  };

  stateDir = builtins.dirOf cfg.stateFile;

  # `extraPackages` on PATH for the `tools.commands` templates
  # (home-manager user units have no package-valued `path` option
  # like NixOS services do, so the daemon binary itself is wrapped).
  daemonPackage =
    if cfg.extraPackages == [ ] then
      cfg.package
    else
      pkgs.symlinkJoin {
        name = "mem2-collect-wrapped";
        paths = [ cfg.package ];
        nativeBuildInputs = [ pkgs.makeWrapper ];
        postBuild = ''
          wrapProgram $out/bin/mem2-collect \
            --prefix PATH : "${lib.makeBinPath cfg.extraPackages}"
        '';
      };
in
{
  options.services.mem2-collect = import ./collector-options.nix {
    inherit lib;
    stateFileDefault = "${config.xdg.stateHome}/mem2-collect/mem2-collect.state.json";
    packageModule = "homeModules.default";
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = (cfg.configFile != null) != (cfg.config != null);
        message = "services.mem2-collect requires exactly one of configFile and config.";
      }
    ];

    systemd.user.services.mem2-collect = {
      Unit = {
        Description = "mem2 collector (files, mail and feeds into mem2)";
        After = [ "network-online.target" ];
        Wants = [ "network-online.target" ];
      };

      Service = {
        Type = "simple";
        ExecStartPre = "${pkgs.coreutils}/bin/mkdir -p ${stateDir}";
        ExecStart = "${daemonPackage}/bin/mem2-collect --config ${collectConfigFile}";

        EnvironmentFile = lib.optional (cfg.environmentFile != null) cfg.environmentFile;

        Restart = "on-failure";
        RestartSec = "3s";
      };

      Install.WantedBy = [ "default.target" ];
    };
  };
}
