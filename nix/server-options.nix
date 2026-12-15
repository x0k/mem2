# The `services.mem2` option set shared by the NixOS module
# (nix/module.nix, which adds its user/firewall options on top) and
# the home-manager user-service module (nix/home-server.nix): one
# declarative option surface for the server in both front-ends.
# Only the defaults that are inherently per-front-end differ — the
# flake module that supplies the default package, and the database
# location.
{
  lib,
  databaseDefault,
  packageModule,
}:
{
  enable = lib.mkEnableOption "mem2, a self-hosted personal memory service (SQLite + FTS5 + sqlite-vec)";

  package = lib.mkOption {
    type = lib.types.package;
    description = ''
      The mem2 package to run. The flake's `${packageModule}` sets
      this to `self.packages.''${system}.mem2` (mkDefault);
      importing the module file directly (without the flake)
      leaves it without a default — set it yourself.
    '';
    example = lib.literalExpression "self.packages.\${system}.mem2";
  };

  address = lib.mkOption {
    type = lib.types.str;
    # 8799 is mem2's default port.
    default = "127.0.0.1:8799";
    description = ''
      `HOST:PORT` to bind. Keep it on loopback and reverse-proxy
      with TLS, or bind `0.0.0.0:8799` only behind a firewall plus
      a strong token.
    '';
  };

  database = lib.mkOption {
    type = lib.types.str;
    default = databaseDefault;
    description = ''
      Path to the SQLite database. Its parent directory is created
      and made writable before start, so keep it in a writable
      location.
    '';
  };

  environmentFile = lib.mkOption {
    type = with lib.types; nullOr path;
    default = null;
    description = ''
      Path to an `EnvironmentFile=`-style file holding the secrets.
      With the default `MEM2_AUTH_MODE=static`, `MEM2_TOKEN` is
      required (generate with `openssl rand -hex 16` or
      `head -c16 /dev/urandom | hexdump -e '16/1 "%02x"`). For OIDC
      set `MEM2_AUTH_MODE=oidc` plus `MEM2_OIDC_ISSUER`,
      `MEM2_OIDC_AUDIENCE` and `MEM2_OIDC_CLIENT_ID`; for Authelia
      forward-auth set `MEM2_AUTH_MODE=forward-auth` plus
      `MEM2_TRUSTED_PROXIES`. Also: `OPENAI_API_KEY`,
      `OPENAI_BASE_URL`, `EMBED_MODEL`, `EMBED_DIM`. Optional
      extras: `MEM2_TITLE` names the instance in the web header
      and tab; `MEM2_SUMMARY` and `MEM2_DECISIONS_MODEL` control
      background gists and capture decisions; `MEM2_CAPTURE_DECISIONS`
      and `MEM2_DECIDE_TIMEOUT_SECS` control the `/decide` route
      used by automatic capture; `MEM2_DISCOVER_TIMEOUT_SECS`
      bounds `/api/v1/discover`; `MEM2_CONSOLIDATION` controls automatic
      encounter consolidation. All these features use
      `OPENAI_API_KEY` and are unavailable without it.

      Keep it mode `600` and out of the world-readable store (for
      example `/run/secrets/mem2.env`, or an agenix/sops secret
      under `/run/agenix/`). Do not put secrets in this nix
      expression: they would land in the world-readable Nix store.
    '';
    example = "/run/secrets/mem2.env";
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
      those. Rendered by the shared nix/server-environment.nix.
      Non-secret values only: secrets (`MEM2_TOKEN`,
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
}
