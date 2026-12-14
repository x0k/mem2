{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2;
  collectCfg = config.services.mem2-collect;
  guiCfg = config.services.mem2-collect-gui;

  # `Environment=` entries from `services.mem2.config`, rendered by
  # the shared nix/server-environment.nix (also used by the
  # home-manager user-service module, nix/home-server.nix).
  mem2Environment = import ./server-environment.nix {
    inherit lib;
    config = cfg.config;
  };

  # The collector's YAML: the user's own config file, or one generated
  # from `config` (with an absolute state_file defaulted in, because a
  # relative one would resolve under the read-only store config).
  # Generation is shared with the home-manager modules
  # (nix/home-gui.nix, nix/home-daemon.nix) via nix/collector-config.nix.
  collectConfigFile = import ./collector-config.nix {
    inherit pkgs lib;
    config = collectCfg.config;
    configFile = collectCfg.configFile;
    stateFile = collectCfg.stateFile;
  };

  collectStateDir = builtins.dirOf collectCfg.stateFile;

  # The GUI's declarative config (nix/gui-options.nix), rendered by
  # the same shared helper as the daemon's. Unlike the daemon, the
  # GUI may also run without one (first-launch dialog), so the
  # helper is only called when a config is actually set.
  hasGuiConfig = guiCfg.config != null || guiCfg.configFile != null;
  collectGuiConfigFile = import ./collector-config.nix {
    inherit pkgs lib;
    config = guiCfg.config;
    configFile = guiCfg.configFile;
    stateFile = guiCfg.stateFile;
  };

  # The GUI package installed system-wide: the shared wrapper
  # (nix/gui-wrapper.nix, also used by the home-manager module)
  # with MEM2_COLLECT_CONFIG pinned to the generated config and
  # --read-only-config, when a declarative config is set.
  guiWrapped = import ./gui-wrapper.nix {
    inherit pkgs lib;
    package = guiCfg.package;
    configPath = if hasGuiConfig then toString collectGuiConfigFile else null;
    readOnlyConfig = hasGuiConfig;
    inherit (guiCfg)
      quitOnClose
      disableAutomaticUpdates
      extraPackages
      apiKeyFile
      ;
  };

  # "127.0.0.1:8799" / "[::]:8799" -> 8799
  port =
    let
      m = builtins.match ".+:([0-9]+)" cfg.address;
    in
    if m == null then
      throw "services.mem2.address ${cfg.address} has no :<port>"
    else
      lib.toInt (builtins.head m);

  stateDir = builtins.dirOf cfg.database;
in
{
  imports = [
    (lib.mkRenamedOptionModule
      [ "services" "mem2-collect" "settings" ]
      [
        "services"
        "mem2-collect"
        "config"
      ]
    )
  ];

  options.services.mem2 =
    (import ./server-options.nix {
      inherit lib;
      databaseDefault = "/var/lib/mem2/mem2.db";
      packageModule = "nixosModules.default";
    })
    // {

      user = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = ''
          Run as this user instead of a dynamic one. `null` (default) means
          `DynamicUser=true`: no persistent account, nothing to create. Set it
          only if you need a stable uid, e.g. to share the database directory
          with a backup user.
        '';
      };

      group = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = "Primary group when `user` is set. Ignored with `DynamicUser`.";
      };

      openFirewall = lib.mkOption {
        type = lib.types.bool;
        default = false;
        description = ''
          Open `port` in the firewall. Only makes sense when `address` is not on
          loopback; the API is then protected by the configured authentication
          mode, so put TLS in front as well.
        '';
      };

    };

  options.services.mem2-collect =
    (import ./collector-options.nix {
      inherit lib;
      stateFileDefault = "/var/lib/mem2-collect/mem2-collect.state.json";
      packageModule = "nixosModules.default";
    })
    // {

      user = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = ''
          Run as this user instead of a dynamic one. `null` (default) means
          `DynamicUser=true`. Set it to the account that owns the collected
          files if they are not world-readable — a dynamic user only sees
          what the permissions and `readOnlyPaths`/`readWritePaths` allow.
        '';
      };

      group = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = "Primary group when `user` is set. Ignored with `DynamicUser`.";
      };

      readOnlyPaths = lib.mkOption {
        type = with lib.types; listOf str;
        default = [ ];
        description = ''
          Paths to bind read-only into the service sandbox (the source trees
          it collects from, e.g. a documents folder or maildir). With
          `ProtectSystem=strict` these are also what make such paths visible
          writable-tree mounts; home directories are not hidden by this
          module (`ProtectHome` is off) because collecting from home is the
          normal case.
        '';
        example = [ "/home/you/Documents" ];
      };

      readWritePaths = lib.mkOption {
        type = with lib.types; listOf str;
        default = [ ];
        description = "Additional writable paths (besides the state directory), e.g. a folder the collector must not modify except for its own markers.";
        example = [ "/srv/inbox" ];
      };

    };

  # Desktop GUI option set, shared with the home-manager module
  # (nix/home-gui.nix) via nix/gui-options.nix so both front-ends
  # expose exactly the same declarative surface. The state file
  # defaults to a `~/`-relative path because the GUI runs as the
  # invoking user, whichever user that is.
  options.services.mem2-collect-gui = import ./gui-options.nix {
    inherit lib;
    stateFileDefault = "~/.local/state/mem2-collect/mem2-collect.state.json";
    packageModule = "nixosModules.default";
  };

  config = lib.mkMerge [
    (lib.mkIf cfg.enable {
      assertions = [
        {
          assertion = !(cfg.config ? MEM2_ADDR || cfg.config ? MEM2_DB || cfg.config ? RUST_LOG);
          message = "services.mem2.config must not set MEM2_ADDR, MEM2_DB or RUST_LOG; use the address, database and logLevel options instead.";
        }
      ];

      systemd.services.mem2 = {
        description = "mem2 personal memory search";
        after = [ "network-online.target" ];
        wants = [ "network-online.target" ];
        wantedBy = [ "multi-user.target" ];

        serviceConfig = {
          Type = "simple";
          ExecStart = "${cfg.package}/bin/mem2";

          DynamicUser = cfg.user == null;
          User = cfg.user;
          Group = cfg.group;
          StateDirectory = "mem2";
          WorkingDirectory = stateDir;

          Environment = [
            "MEM2_ADDR=${cfg.address}"
            "MEM2_DB=${cfg.database}"
            "RUST_LOG=${cfg.logLevel}"
          ]
          ++ mem2Environment;
          EnvironmentFile = lib.optional (cfg.environmentFile != null) cfg.environmentFile;

          Restart = "on-failure";
          RestartSec = "3s";

          # Hardening. ProtectSystem=strict + ReadWritePaths means the process can
          # only write its own state directory (and /tmp, which PrivateTmp empties).
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ProtectHome = true;
          ProtectKernelTunables = true;
          ProtectKernelModules = true;
          ProtectControlGroups = true;
          RestrictSUIDSGID = true;
          LockPersonality = true;
          RestrictNamespaces = true;
          ReadWritePaths = [ stateDir ];
          CapabilityBoundingSet = "";
          AmbientCapabilities = "";
        };

        unitConfig = {
          StartLimitIntervalSec = "60s";
          StartLimitBurst = "5";
        };
      };

      networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ port ];

      users.groups = lib.optionalAttrs (cfg.group != null) {
        "${cfg.group}" = { };
      };
      users.users = lib.optionalAttrs (cfg.user != null) {
        "${cfg.user}" = {
          isSystemUser = true;
        }
        // lib.optionalAttrs (cfg.group != null) {
          group = cfg.group;
        };
      };
    })

    (lib.mkIf collectCfg.enable {
      assertions = [
        {
          assertion = (collectCfg.configFile != null) != (collectCfg.config != null);
          message = "services.mem2-collect requires exactly one of configFile and config.";
        }
      ];

      systemd.services.mem2-collect = {
        description = "mem2 collector (files, mail and feeds into mem2)";
        after = [ "network-online.target" ];
        wants = [ "network-online.target" ];
        wantedBy = [ "multi-user.target" ];
        path = collectCfg.extraPackages;

        serviceConfig = {
          Type = "simple";
          ExecStart = "${collectCfg.package}/bin/mem2-collect --config ${collectConfigFile}";

          DynamicUser = collectCfg.user == null;
          User = collectCfg.user;
          Group = collectCfg.group;
          StateDirectory = "mem2-collect";

          EnvironmentFile = lib.optional (collectCfg.environmentFile != null) collectCfg.environmentFile;

          Restart = "on-failure";
          RestartSec = "3s";

          # Hardening. Unlike the server, the collector's job is reading
          # the user's own trees, so ProtectHome stays off (a dynamic
          # user still only reads what permissions allow) and the caller
          # lists the source trees in readOnlyPaths/readWritePaths.
          # Writes are otherwise confined to the state directory.
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ProtectKernelTunables = true;
          ProtectKernelModules = true;
          ProtectControlGroups = true;
          RestrictSUIDSGID = true;
          LockPersonality = true;
          RestrictNamespaces = true;
          ReadWritePaths = [ collectStateDir ] ++ collectCfg.readWritePaths;
          ReadOnlyPaths = collectCfg.readOnlyPaths;
          CapabilityBoundingSet = "";
          AmbientCapabilities = "";
        };

        unitConfig = {
          StartLimitIntervalSec = "60s";
          StartLimitBurst = "5";
        };
      };

      users.groups = lib.optionalAttrs (collectCfg.group != null) {
        "${collectCfg.group}" = { };
      };
      users.users = lib.optionalAttrs (collectCfg.user != null) {
        "${collectCfg.user}" = {
          isSystemUser = true;
        }
        // lib.optionalAttrs (collectCfg.group != null) {
          group = collectCfg.group;
        };
      };
    })

    (lib.mkIf guiCfg.enable {
      assertions = [
        {
          assertion = !(guiCfg.config != null && guiCfg.configFile != null);
          message = "services.mem2-collect-gui requires at most one of configFile and config.";
        }
      ];

      environment.systemPackages = [ guiWrapped ];
    })
  ];
}
