{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2;
  collectCfg = config.services.mem2-collect;

  # `Environment=` entries from `services.mem2.config`: keys are
  # environment variable names verbatim, values are stringified
  # (booleans become 1/0, which the server's boolean parser accepts;
  # note Nix's `toString false` is "" so booleans are handled explicitly).
  mem2Environment = lib.mapAttrsToList (
    name: value:
    "${name}=${if builtins.isBool value then (if value then "1" else "0") else toString value}"
  ) cfg.config;

  # The collector's YAML: the user's own config file, or one generated
  # from `config` (with an absolute state_file defaulted in, because a
  # relative one would resolve under the read-only store config).
  collectConfigFile =
    if collectCfg.configFile != null then
      collectCfg.configFile
    else if collectCfg.config != null then
      (pkgs.formats.yaml { }).generate "mem2-collect.yaml" (
        collectCfg.config
        // lib.optionalAttrs (!(collectCfg.config ? state_file)) {
          state_file = collectCfg.stateFile;
        }
      )
    else
      # (The enabled config also asserts this for toplevel builds;
      # throwing here keeps direct unit evaluation readable too.)
      throw "services.mem2-collect requires exactly one of configFile and config.";

  collectStateDir = builtins.dirOf collectCfg.stateFile;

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

    config = lib.mkOption {
      type =
        with lib.types;
        attrsOf (oneOf [
          str
          int
          bool
        ]);
      default = { };
      description = ''
        mem2 server configuration as environment variables, emitted
        as `Environment=` entries verbatim (keys are variable names;
        booleans become 1/0): e.g. `MEM2_AUTH_MODE`, `MEM2_OIDC_ISSUER`,
        `EMBED_MODEL`, `MEM2_TITLE`, `MEM2_SUMMARY`. See `.env.example`
        for the full list. Do not set `MEM2_ADDR`, `MEM2_DB` or
        `RUST_LOG` here — `address`, `database` and `logLevel` own
        those. Non-secret values only: secrets (`MEM2_TOKEN`,
        `OPENAI_API_KEY`, `MEM2_DATABASE_URL`) belong in
        `environmentFile`, never in this expression (the Nix store is
        world-readable). The server validates values at startup.
      '';
      example = {
        MEM2_TITLE = "mem2";
        MEM2_AUTH_MODE = "oidc";
        MEM2_OIDC_ISSUER = "https://auth.example.com";
        MEM2_OIDC_AUDIENCE = "mem2";
        MEM2_OIDC_CLIENT_ID = "mem2-web";
      };
    };

  };

  options.services.mem2-collect = {
    enable = lib.mkEnableOption "mem2-collect, the user-hosted collector daemon (files, mail and feeds into a mem2 server)";

    package = lib.mkOption {
      type = lib.types.package;
      description = ''
        The mem2-collect package to run. The flake's `nixosModules.default`
        sets this to `self.packages.''${system}.mem2-collect` (mkDefault);
        import `nix/module.nix` directly and set it yourself.
      '';
      example = lib.literalExpression "self.packages.\${system}.mem2-collect";
    };

    configFile = lib.mkOption {
      type = with lib.types; nullOr path;
      default = null;
      description = ''
        Path to a mem2-collect.yaml (see `collector/mem2-collect.example.yaml`).
        Exactly one of `configFile` and `config` must be set. Secrets stay
        out of the file (`server.token_env`, `password_env`, ... name
        variables; see `environmentFile`). With a hand-written file, set an
        absolute `state_file:` in it — the default would put the state file
        next to the config, which is rarely writable for the service user.
      '';
      example = "/etc/mem2-collect.yaml";
    };

    config = lib.mkOption {
      type = with lib.types; nullOr (attrsOf anything);
      default = null;
      description = ''
        mem2-collect configuration as an attribute set, rendered to YAML
        verbatim (see `collector/mem2-collect.example.yaml` for the
        shape, including the `tools.commands` templates for external
        programs — declare those programs with `extraPackages`).
        Exactly one of `configFile` and `config` must be set. Unless
        `config.state_file` is set (absolute), `stateFile` below is
        written in. Relative `path:` values in sources resolve against
        the generated config's directory (the Nix store), so use absolute
        source paths here.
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
        `EnvironmentFile=`-style file holding the secrets the config names:
        `MEM2_API_KEY` (or `MEM2_TOKEN`), plus any `*_env` variables your
        sources use (IMAP/YouTube/...). Keep it mode `600` owned by root,
        e.g. `/run/secrets/mem2-collect.env` filled in by your secret
        manager. Do not put secrets in `config` — they would land in the
        world-readable Nix store.
      '';
      example = "/run/secrets/mem2-collect.env";
    };

    stateFile = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/mem2-collect/mem2-collect.state.json";
      description = ''
        Where the collector keeps its scan state (content hashes, cursors).
        Its parent directory is created and made writable through
        `StateDirectory`, so keep it under `/var/lib/mem2-collect`. Used as
        the generated config's `state_file` when `config` has none; with
        `configFile`, the file itself must point here (or at another path
        in `readWritePaths`).
      '';
    };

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

    extraPackages = lib.mkOption {
      type = with lib.types; listOf package;
      default = [ ];
      description = ''
        Packages put on the collector service's PATH: the external
        programs the `tools.commands` templates invoke by bare name
        (yt-dlp, ffmpeg, pdftotext, tesseract, whisper, ...), plus
        any dependencies of custom pre_extract/post_capture scripts.
        Templates may instead use absolute store paths
        (`''${pkgs.yt-dlp}/bin/yt-dlp ...`), in which case the package
        needs no PATH entry.
      '';
      example = lib.literalExpression "[ pkgs.yt-dlp pkgs.ffmpeg ]";
    };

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
  ];
}
