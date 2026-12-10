{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2;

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
  options.services.mem2 = {
    enable = lib.mkEnableOption "mem2, a self-hosted personal memory service (SQLite + FTS5 + sqlite-vec)";

    package = lib.mkOption {
      type = lib.types.package;
      description = ''
        The mem2 package to run. The flake's `nixosModules.default` sets this to
        `self.packages.''${system}.default`; import `nix/module.nix` directly
        (plain NixOS, no flake) and set it yourself, e.g. from a fetched
        tarball or `pkgs.rustPlatform.buildRustPackage`.
      '';
      example = lib.literalExpression "self.packages.\${system}.default";
    };

    address = lib.mkOption {
      type = lib.types.str;
      # 8799 is mem2's default port.
      default = "127.0.0.1:8799";
      description = ''
        `HOST:PORT` to bind. Keep it on loopback and reverse-proxy with TLS, or
        bind `0.0.0.0:8799` only behind a firewall plus a strong token.
      '';
    };

    database = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/mem2/mem2.db";
      description = ''
        Path to the SQLite database. Its parent directory is created and made
        writable through `StateDirectory`, so keep it under `/var/lib/mem2`.
      '';
    };

    environmentFile = lib.mkOption {
      type = with lib.types; nullOr path;
      default = null;
      description = ''
        Path to an `EnvironmentFile=`-style file holding the secrets. With the
        default `MEM2_AUTH_MODE=static`, `MEM2_TOKEN` is required (generate with
        `openssl rand -hex 16` or `head -c16 /dev/urandom | hexdump -e '16/1
        "%02x"`). For OIDC set `MEM2_AUTH_MODE=oidc` plus
        `MEM2_OIDC_ISSUER`, `MEM2_OIDC_AUDIENCE` and `MEM2_OIDC_CLIENT_ID`; for
        Authelia forward-auth set `MEM2_AUTH_MODE=forward-auth` plus
        `MEM2_TRUSTED_PROXIES`. Also: `OPENAI_API_KEY`, `OPENAI_BASE_URL`,
        `EMBED_MODEL`, `EMBED_DIM`. Optional extras: `MEM2_TITLE` names the
        instance in the web header and tab; `MEM2_SUMMARY` and
        `MEM2_DECISIONS_MODEL` control background gists and capture decisions;
        `MEM2_CAPTURE_DECISIONS` and `MEM2_DECIDE_TIMEOUT_SECS` control the
        `/decide` route used by automatic capture; `MEM2_DISCOVER_TIMEOUT_SECS`
        bounds `/discover`; `MEM2_CONSOLIDATION` controls automatic encounter
        consolidation. All these features use `OPENAI_API_KEY` and are
        unavailable without it.

        Keep it mode `600` and owned by root, for example
        `/run/secrets/mem2.env` or `/etc/mem2/env` created with
        `install -m 600 /dev/null /etc/mem2/env`. Do not put secrets in this
        nix expression: they would land in the world-readable Nix store.
      '';
      example = "/etc/mem2/env";
    };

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

    logLevel = lib.mkOption {
      type = lib.types.str;
      default = "info";
      description = "Value for `RUST_LOG` (`info`, `mem2=debug,info`, ...).";
    };
  };

  config = lib.mkIf cfg.enable {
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
        ];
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
        group = cfg.group;
        isSystemUser = true;
      };
    };
  };
}
