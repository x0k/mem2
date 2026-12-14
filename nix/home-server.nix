# Home-manager user-service module for the mem2 server: the
# counterpart of the NixOS `services.mem2` service (nix/module.nix)
# for a per-user install (desktop, NAS login session, container
# home). Same declarative `config` option, rendered by the shared
# nix/server-environment.nix; runs as a systemd user service, so
# there is no dynamic user, firewall opening or system state
# directory — the database defaults under xdg.stateHome. The option
# set itself is shared with the NixOS module via
# nix/server-options.nix.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2;

  mem2Environment = import ./server-environment.nix {
    inherit lib;
    config = cfg.config;
  };

  databaseDir = builtins.dirOf cfg.database;
in
{
  options.services.mem2 = import ./server-options.nix {
    inherit lib;
    databaseDefault = "${config.xdg.stateHome}/mem2/mem2.db";
    packageModule = "homeModules.default";
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = !(cfg.config ? MEM2_ADDR || cfg.config ? MEM2_DB || cfg.config ? RUST_LOG);
        message = "services.mem2.config must not set MEM2_ADDR, MEM2_DB or RUST_LOG; use the address, database and logLevel options instead.";
      }
    ];

    systemd.user.services.mem2 = {
      Unit = {
        Description = "mem2 personal memory search";
        After = [ "network-online.target" ];
        Wants = [ "network-online.target" ];
      };

      Service = {
        Type = "simple";
        ExecStartPre = "${pkgs.coreutils}/bin/mkdir -p ${databaseDir}";
        ExecStart = "${cfg.package}/bin/mem2";

        Environment = [
          "MEM2_ADDR=${cfg.address}"
          "MEM2_DB=${cfg.database}"
          "RUST_LOG=${cfg.logLevel}"
        ]
        ++ mem2Environment;
        EnvironmentFile = lib.optional (cfg.environmentFile != null) cfg.environmentFile;

        Restart = "on-failure";
        RestartSec = "3s";
      };

      Install.WantedBy = [ "default.target" ];
    };
  };
}
