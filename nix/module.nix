{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2;
  collectCfg = config.services.mem2-collect;

  # `Environment=` entries for the mem2 server's typed options (all
  # non-secret; secrets stay in `environmentFile`). Each helper emits
  # nothing while its option is unset, so the unit is unchanged unless
  # the user opts in.
  optEnvStr = name: value: lib.optional (value != null) "${name}=${value}";
  optEnvInt = name: value: lib.optional (value != null) "${name}=${toString value}";
  optEnvBool = name: value: lib.optional (value != null) "${name}=${if value then "1" else "0"}";

  mem2Environment =
    optEnvStr "MEM2_DB_BACKEND" cfg.databaseBackend
    ++ optEnvStr "MEM2_AUTH_MODE" cfg.authentication.mode
    ++ optEnvStr "MEM2_OIDC_ISSUER" cfg.authentication.oidc.issuer
    ++ optEnvStr "MEM2_OIDC_AUDIENCE" cfg.authentication.oidc.audience
    ++ optEnvStr "MEM2_OIDC_CLIENT_ID" cfg.authentication.oidc.clientId
    ++ lib.optional (cfg.authentication.trustedProxies != [ ]) (
      "MEM2_TRUSTED_PROXIES=${lib.concatStringsSep "," cfg.authentication.trustedProxies}"
    )
    ++ optEnvStr "OPENAI_BASE_URL" cfg.embeddings.baseUrl
    ++ optEnvStr "EMBED_MODEL" cfg.embeddings.model
    ++ optEnvInt "EMBED_DIM" cfg.embeddings.dimension
    ++ optEnvInt "MEM2_EMBED_BATCH" cfg.embeddings.batchSize
    ++ optEnvStr "MEM2_TITLE" cfg.title
    ++ optEnvInt "MEM2_MAX_BODY_BYTES" cfg.limits.maxBodyBytes
    ++ optEnvInt "MEM2_MAX_QUERY_CHARS" cfg.limits.maxQueryChars
    ++ optEnvInt "MEM2_CHUNK_TARGET" cfg.limits.chunkTarget
    ++ optEnvInt "MEM2_CHUNK_OVERLAP" cfg.limits.chunkOverlap
    ++ optEnvInt "MEM2_REQUEST_TIMEOUT_SECS" cfg.timeouts.requestSecs
    ++ optEnvInt "MEM2_SEARCH_TIMEOUT_SECS" cfg.timeouts.searchSecs
    ++ optEnvInt "MEM2_DISCOVER_TIMEOUT_SECS" cfg.timeouts.discoverSecs
    ++ optEnvInt "MEM2_SESSION_IDLE_SECS" cfg.sessions.idleSecs
    ++ optEnvInt "MEM2_SESSION_MAX_SECS" cfg.sessions.maxSecs
    ++ optEnvBool "MEM2_SUMMARY" cfg.summary.enable
    ++ optEnvStr "MEM2_SUMMARY_MODEL" cfg.summary.model
    ++ optEnvInt "MEM2_SUMMARY_MAX_CHARS" cfg.summary.maxChars
    ++ optEnvInt "MEM2_SUMMARY_TIMEOUT_SECS" cfg.summary.timeoutSecs
    ++ optEnvBool "MEM2_CATEGORIZE" cfg.categorize.enable
    ++ optEnvInt "MEM2_CATEGORIZE_MAX_CHARS" cfg.categorize.maxChars
    ++ optEnvInt "MEM2_CATEGORIZE_TIMEOUT_SECS" cfg.categorize.timeoutSecs
    ++ optEnvStr "MEM2_CAPTURE_DECISIONS" cfg.captureDecisions.mode
    ++ optEnvStr "MEM2_DECISIONS_MODEL" cfg.captureDecisions.model
    ++ optEnvInt "MEM2_DECIDE_TIMEOUT_SECS" cfg.captureDecisions.timeoutSecs
    ++ optEnvBool "MEM2_CONSOLIDATION" cfg.consolidation.enable
    ++ optEnvInt "MEM2_CONSOLIDATE_INTERVAL_SECS" cfg.consolidation.intervalSecs
    ++ optEnvInt "MEM2_CONSOLIDATE_RETRY_SECS" cfg.consolidation.retrySecs
    ++ lib.optional (cfg.corsOrigins != [ ]) (
      "MEM2_CORS_ORIGINS=${lib.concatStringsSep "," cfg.corsOrigins}"
    )
    ++ lib.mapAttrsToList (name: value: "${name}=${value}") cfg.extraEnvironment;

  # The collector's `tools:` block, mirroring the YAML 1:1: the typed
  # options under `services.mem2-collect.tools` are merged over
  # whatever the user already put in `settings.tools` (typed options
  # win per field/command when set). Programs are declared with
  # `extraPackages` (put on the service PATH, so templates can use
  # bare binary names) or referenced by absolute store path in the
  # templates themselves.
  collectBaseSettings = if collectCfg.settings == null then { } else collectCfg.settings;
  collectUserTools = collectBaseSettings.tools or { };

  collectTypedCommands = lib.filterAttrs (_: value: value != null) collectCfg.tools.commands;

  collectSttAttrs =
    lib.optionalAttrs (collectCfg.tools.stt.url != null) { url = collectCfg.tools.stt.url; }
    // lib.optionalAttrs (collectCfg.tools.stt.model != null) { model = collectCfg.tools.stt.model; }
    // lib.optionalAttrs (collectCfg.tools.stt.apiKeyEnv != null) {
      api_key_env = collectCfg.tools.stt.apiKeyEnv;
    }
    // lib.optionalAttrs (collectCfg.tools.stt.language != null) {
      language = collectCfg.tools.stt.language;
    }
    // lib.optionalAttrs (collectCfg.tools.stt.chunkMb != null) {
      chunk_mb = collectCfg.tools.stt.chunkMb;
    }
    // lib.optionalAttrs (collectCfg.tools.stt.chunkSecs != null) {
      chunk_secs = collectCfg.tools.stt.chunkSecs;
    };

  collectEffectiveCommands = (collectUserTools.commands or { }) // collectTypedCommands;

  collectToolsResult =
    collectUserTools
    // lib.optionalAttrs (collectEffectiveCommands != { }) {
      commands = collectEffectiveCommands;
    }
    // lib.optionalAttrs (collectCfg.tools.ocrMode != null) { ocr_mode = collectCfg.tools.ocrMode; }
    // lib.optionalAttrs (collectCfg.tools.ocrBelowChars != null) {
      ocr_below_chars = collectCfg.tools.ocrBelowChars;
    }
    // lib.optionalAttrs (collectSttAttrs != { }) {
      stt = (collectUserTools.stt or { }) // collectSttAttrs;
    };

  # Whether any typed `tools.*` option is in play (drives the
  # settings-vs-configFile assertion below).
  collectHasToolsOptions =
    collectTypedCommands != { }
    || collectCfg.tools.ocrMode != null
    || collectCfg.tools.ocrBelowChars != null
    || collectSttAttrs != { };

  # Packages for the service PATH (see `extraPackages`).
  collectToolPackages = collectCfg.extraPackages;

  # The collector's YAML: the user's own config file, or one generated
  # from `settings` (with an absolute state_file defaulted in, because a
  # relative one would resolve under the read-only store config).
  collectConfigFile =
    if collectCfg.configFile != null then
      collectCfg.configFile
    else if collectCfg.settings != null then
      (pkgs.formats.yaml { }).generate "mem2-collect.yaml" (
        collectBaseSettings
        // lib.optionalAttrs (!(collectBaseSettings ? state_file)) {
          state_file = collectCfg.stateFile;
        }
        // lib.optionalAttrs (collectToolsResult != { }) { tools = collectToolsResult; }
      )
    else
      # (The enabled config also asserts this for toplevel builds;
      # throwing here keeps direct unit evaluation readable too.)
      throw "services.mem2-collect requires exactly one of configFile and settings.";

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

    # Everything below is emitted as `Environment=` entries only when
    # set (null/empty default), so existing units are unchanged unless
    # the user opts in. Secrets are deliberately not options here —
    # `MEM2_TOKEN`, `OPENAI_API_KEY` and `MEM2_DATABASE_URL` belong in
    # `environmentFile`, never in this expression (the Nix store is
    # world-readable). The server validates combinations at startup
    # with its own errors; see `server/src/config.rs`.
    title = lib.mkOption {
      type = with lib.types; nullOr str;
      default = null;
      description = "Instance name in the web header and tab (`MEM2_TITLE`, 1–48 characters).";
    };

    databaseBackend = lib.mkOption {
      type =
        with lib.types;
        nullOr (enum [
          "sqlite"
          "postgres"
        ]);
      default = null;
      description = ''
        Database backend (`MEM2_DB_BACKEND`). `postgres` additionally
        needs `MEM2_DATABASE_URL` in `environmentFile` (it may carry a
        password) and a server with the pgvector and pg_trgm extensions.
      '';
    };

    authentication = {
      mode = lib.mkOption {
        type =
          with lib.types;
          nullOr (enum [
            "static"
            "oidc"
            "forward-auth"
          ]);
        default = null;
        description = "Sign-in mode (`MEM2_AUTH_MODE`). Unset means the server default (`static`, needs `MEM2_TOKEN` from `environmentFile`).";
      };

      oidc = {
        issuer = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "OIDC issuer URL (`MEM2_OIDC_ISSUER`, required with `authentication.mode = \"oidc\"`).";
        };

        audience = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "OIDC audience (`MEM2_OIDC_AUDIENCE`, required with `authentication.mode = \"oidc\"`).";
        };

        clientId = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "OIDC browser client id (`MEM2_OIDC_CLIENT_ID`, required with `authentication.mode = \"oidc\"`).";
        };
      };

      trustedProxies = lib.mkOption {
        type = with lib.types; listOf str;
        default = [ ];
        description = ''
          Exact proxy IP addresses allowed to set the `Remote-User`
          header (`MEM2_TRUSTED_PROXIES`, required with
          `authentication.mode = "forward-auth"`). No CIDR ranges.
        '';
        example = [
          "127.0.0.1"
          "::1"
        ];
      };
    };

    embeddings = {
      baseUrl = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = "OpenAI-compatible API base URL (`OPENAI_BASE_URL`). The key itself stays in `environmentFile` (`OPENAI_API_KEY`).";
        example = "https://api.openai.com/v1";
      };

      model = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = ''
          Embedding model (`EMBED_MODEL`). Pinned for the life of an
          archive: changing it on an existing database makes the server
          refuse to start — use a fresh `database` instead.
        '';
      };

      dimension = lib.mkOption {
        type = with lib.types; nullOr (ints.between 1 2048);
        default = null;
        description = "Embedding vector width (`EMBED_DIM`). Must match the model; same fresh-archive caveat as `embeddings.model`.";
      };

      batchSize = lib.mkOption {
        type = with lib.types; nullOr (ints.between 1 256);
        default = null;
        description = "Chunks per embeddings request (`MEM2_EMBED_BATCH`).";
      };
    };

    limits = {
      maxBodyBytes = lib.mkOption {
        type = with lib.types; nullOr (ints.between 1024 8000000);
        default = null;
        description = "Largest capture body accepted (`MEM2_MAX_BODY_BYTES`); also the HTTP body cap.";
      };

      maxQueryChars = lib.mkOption {
        type = with lib.types; nullOr (ints.between 8 2147483647);
        default = null;
        description = "Largest search query accepted (`MEM2_MAX_QUERY_CHARS`).";
      };

      chunkTarget = lib.mkOption {
        type = with lib.types; nullOr (ints.between 256 8192);
        default = null;
        description = "Target chunk size in characters (`MEM2_CHUNK_TARGET`).";
      };

      chunkOverlap = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Chunk overlap in characters (`MEM2_CHUNK_OVERLAP`); the server requires it below half of `limits.chunkTarget`.";
      };
    };

    timeouts = {
      requestSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Whole-request wall clock in seconds (`MEM2_REQUEST_TIMEOUT_SECS`).";
      };

      searchSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Budget for the query-embedding call inside search, in seconds (`MEM2_SEARCH_TIMEOUT_SECS`).";
      };

      discoverSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Budget for the web-search call behind `/discover`, in seconds (`MEM2_DISCOVER_TIMEOUT_SECS`).";
      };
    };

    sessions = {
      idleSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Browser-session idle timeout in seconds (`MEM2_SESSION_IDLE_SECS`, default 12 hours).";
      };

      maxSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Absolute browser-session lifetime in seconds (`MEM2_SESSION_MAX_SECS`, default 30 days). Must not be below `sessions.idleSecs`.";
      };
    };

    summary = {
      enable = lib.mkOption {
        type = with lib.types; nullOr bool;
        default = null;
        description = "Background summaries (`MEM2_SUMMARY`, default on). Needs `OPENAI_API_KEY` from `environmentFile`.";
      };

      model = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = "Model id for summaries (`MEM2_SUMMARY_MODEL`); unset lets the provider choose its default.";
      };

      maxChars = lib.mkOption {
        type = with lib.types; nullOr (ints.between 500 50000);
        default = null;
        description = "Body characters sent to the summary endpoint (`MEM2_SUMMARY_MAX_CHARS`).";
      };

      timeoutSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Budget for one summary call, in seconds (`MEM2_SUMMARY_TIMEOUT_SECS`).";
      };
    };

    categorize = {
      enable = lib.mkOption {
        type = with lib.types; nullOr bool;
        default = null;
        description = "Background categorization (`MEM2_CATEGORIZE`, default on). Needs `OPENAI_API_KEY` from `environmentFile`.";
      };

      maxChars = lib.mkOption {
        type = with lib.types; nullOr (ints.between 500 50000);
        default = null;
        description = "Body characters sent to the categorization endpoint (`MEM2_CATEGORIZE_MAX_CHARS`).";
      };

      timeoutSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Budget for one categorization call, in seconds (`MEM2_CATEGORIZE_TIMEOUT_SECS`).";
      };
    };

    captureDecisions = {
      mode = lib.mkOption {
        type =
          with lib.types;
          nullOr (enum [
            "off"
            "ambiguous"
            "all"
          ]);
        default = null;
        description = "How much automatic capture may ask the decision model (`MEM2_CAPTURE_DECISIONS`, default `ambiguous`).";
      };

      model = lib.mkOption {
        type = with lib.types; nullOr str;
        default = null;
        description = "Model id for capture decisions and categorization (`MEM2_DECISIONS_MODEL`); unset lets the provider choose.";
      };

      timeoutSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "Budget for one capture-decision call, in seconds (`MEM2_DECIDE_TIMEOUT_SECS`).";
      };
    };

    consolidation = {
      enable = lib.mkOption {
        type = with lib.types; nullOr bool;
        default = null;
        description = "Automatic encounter consolidation (`MEM2_CONSOLIDATION`, default on).";
      };

      intervalSecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "How often the consolidation worker reviews due documents, in seconds (`MEM2_CONSOLIDATE_INTERVAL_SECS`).";
      };

      retrySecs = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "How long a deferred consolidation waits before retrying, in seconds (`MEM2_CONSOLIDATE_RETRY_SECS`).";
      };
    };

    corsOrigins = lib.mkOption {
      type = with lib.types; listOf str;
      default = [ ];
      description = "Exact browser origins allowed to call the API (`MEM2_CORS_ORIGINS`). Empty means same-origin only. No wildcards.";
      example = [ "https://mem.example" ];
    };

    extraEnvironment = lib.mkOption {
      type = with lib.types; attrsOf str;
      default = { };
      description = ''
        Escape hatch: additional `Environment=` entries (name =
        value), for server variables without a typed option above.
        Non-secret values only — secrets belong in `environmentFile`,
        and a name set here should not also be set there.
      '';
      example = {
        MEM2_EMBED_BATCH = "16";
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
        Exactly one of `configFile` and `settings` must be set. Secrets stay
        out of the file (`server.token_env`, `password_env`, ... name
        variables; see `environmentFile`). With a hand-written file, set an
        absolute `state_file:` in it — the default would put the state file
        next to the config, which is rarely writable for the service user.
      '';
      example = "/etc/mem2-collect.yaml";
    };

    settings = lib.mkOption {
      type = with lib.types; nullOr (attrsOf anything);
      default = null;
      description = ''
        mem2-collect configuration as an attribute set, rendered to YAML.
        Exactly one of `configFile` and `settings` must be set. Unless
        `settings.state_file` is set (absolute), `stateFile` below is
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
        manager. Do not put secrets in `settings` — they would land in the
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
        the generated config's `state_file` when `settings` has none; with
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

    # External extraction tools (`tools:` in the collector config).
    # Nothing is auto-detected by the collector: a capability exists
    # only when a command is configured for it. These options mirror
    # the `tools:` block 1:1 and are merged into the generated config,
    # so they require `settings` (with `configFile`, write the same
    # block in the file itself and use `extraPackages` for the PATH).
    # Per command/field, `settings.tools` is overridden by the typed
    # option below when set.
    tools = {
      commands = (
        let
          descriptions = {
            extract_pdf_text = "Extract text from a PDF (e.g. poppler-utils). Placeholders: {file}, {dir} (the file's folder), {stem}; text is read from stdout.";
            ocr_image = "OCR one image (e.g. tesseract). Placeholders: {file}, {dir}, {stem}; text is read from stdout.";
            render_pdf_pages = "Render PDF pages to images (e.g. poppler-utils). Placeholders: {file}, {dir} (fresh temp folder), {stem}; writes files into {dir}.";
            ocr_pdf = "OCR a whole PDF (e.g. ocrmypdf). Placeholders: {file}, {dir} (fresh temp folder), {stem}; writes files into {dir}.";
            transcribe = "Transcribe one audio file (e.g. whisper / whisper-cli). Placeholders: {file}, {dir} (the file's folder), {stem}; transcript from stdout or {stem}.txt.";
            fetch_subtitles = "Fetch a video's published subtitles (e.g. yt-dlp). Placeholders: {url}, {dir} (fresh temp folder), {stem} (video id); writes a subtitle file into {dir}.";
            download_audio = "Download a video's audio track (e.g. yt-dlp). Placeholders: {url}, {dir} (fresh temp folder), {stem} (video id); writes an audio file into {dir}.";
            extract_audio = "Extract a video's audio track (e.g. ffmpeg). Placeholders: {file}, {dir} (fresh temp folder), {stem}; writes an audio file into {dir}.";
            extract_subtitles = "Extract a video's embedded subtitles (e.g. ffmpeg). Placeholders: {file}, {dir}, {stem}; subtitles are read from stdout.";
            segment_audio = "Split audio for the STT API (e.g. ffmpeg). Placeholders: {file}, {dir} (fresh temp folder), {stem}, {secs}; writes segments into {dir}.";
            prepare_pdf = "Decrypt/repair an encrypted PDF before extraction (e.g. qpdf). Placeholders: {file}, {dir} (fresh temp folder), {stem}, {password}; writes into {dir}.";
            pre_extract = "Hook run on a temp copy of each binary file before extraction; the script edits the copy in place. Placeholders: {file}, {dir} (fresh temp folder), {stem}.";
            post_capture = "Hook run after the server accepts a capture. Placeholders: {file}, {dir} (the file's folder), {stem}, {external_id}.";
          };
        in
        lib.genAttrs (lib.attrNames descriptions) (
          name:
          lib.mkOption {
            type = with lib.types; nullOr str;
            default = null;
            description = descriptions.${name};
          }
        )
      );

      ocrMode = lib.mkOption {
        type =
          with lib.types;
          nullOr (enum [
            "auto"
            "force"
            "skip"
          ]);
        default = null;
        description = "`tools.ocr_mode`: `auto` (default) OCRs PDFs/pages with little embedded text, `force` always OCRs PDFs, `skip` never OCRs PDFs (images still OCR).";
      };

      ocrBelowChars = lib.mkOption {
        type = with lib.types; nullOr ints.positive;
        default = null;
        description = "`tools.ocr_below_chars`: below this many extracted characters a PDF counts as a scan (default 300).";
      };

      stt = {
        url = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "`tools.stt.url`: OpenAI-compatible speech-to-text endpoint (`POST /audio/transcriptions`). Tried before the local `transcribe` command; failures fall back to it. The API key stays in `environmentFile` (see `apiKeyEnv`).";
          example = "https://api.openai.com/v1";
        };

        model = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "`tools.stt.model` (default `whisper-1` on the collector side).";
        };

        apiKeyEnv = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "`tools.stt.api_key_env`: name (not value) of the environment variable holding the STT API key, e.g. `OPENAI_API_KEY`.";
        };

        language = lib.mkOption {
          type = with lib.types; nullOr str;
          default = null;
          description = "`tools.stt.language`.";
        };

        chunkMb = lib.mkOption {
          type = with lib.types; nullOr (ints.between 1 25);
          default = null;
          description = "`tools.stt.chunk_mb`: size cap in MiB when segmenting audio for the API upload limit (effective segment length is whichever of chunkMb/chunkSecs hits first).";
        };

        chunkSecs = lib.mkOption {
          type = with lib.types; nullOr ints.positive;
          default = null;
          description = "`tools.stt.chunk_secs`: duration cap in seconds for STT API segmentation.";
        };
      };

    };
  };

  config = lib.mkMerge [
    (lib.mkIf cfg.enable {
      # Cross-field checks the server also enforces at startup; these
      # only compare values set through the typed options themselves.
      assertions = [
        {
          assertion =
            cfg.limits.chunkTarget == null
            || cfg.limits.chunkOverlap == null
            || cfg.limits.chunkOverlap < cfg.limits.chunkTarget / 2;
          message = "services.mem2.limits.chunkOverlap must stay below half of services.mem2.limits.chunkTarget.";
        }
        {
          assertion =
            cfg.sessions.idleSecs == null
            || cfg.sessions.maxSecs == null
            || cfg.sessions.idleSecs <= cfg.sessions.maxSecs;
          message = "services.mem2.sessions.idleSecs must not exceed services.mem2.sessions.maxSecs.";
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
          assertion = (collectCfg.configFile != null) != (collectCfg.settings != null);
          message = "services.mem2-collect requires exactly one of configFile and settings.";
        }
        {
          assertion = !collectHasToolsOptions || collectCfg.settings != null;
          message = "services.mem2-collect.tools.* options require `settings` (they are merged into the generated config). With `configFile`, put tools.commands in the file itself and use `extraPackages` for the service PATH.";
        }
      ];

      systemd.services.mem2-collect = {
        description = "mem2 collector (files, mail and feeds into mem2)";
        after = [ "network-online.target" ];
        wants = [ "network-online.target" ];
        wantedBy = [ "multi-user.target" ];
        path = collectToolPackages;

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
