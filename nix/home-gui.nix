# Home-manager module for the mem2 desktop GUI (collector-gui).
#
# The GUI counterpart of the NixOS `services.mem2-collect` daemon
# module (nix/module.nix) and of the NixOS
# `services.mem2-collect-gui` option there: same declarative
# `config` attribute set and wrapper, shared via
# nix/collector-config.nix, nix/gui-options.nix and
# nix/gui-wrapper.nix. The generated config is deployed as an
# xdg.configFile symlink and the wrapper pins MEM2_COLLECT_CONFIG
# to it; because it lives in the read-only store, the GUI is
# launched with --read-only-config (the app then disables its
# config editors and refuses config saves). With neither `config`
# nor `configFile` set, no config is deployed and the GUI keeps its
# first-launch dialog + keyring flow, unchanged.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.mem2-collect-gui;

  hasDeclarativeConfig = cfg.config != null || cfg.configFile != null;

  # Same generation as the NixOS daemon module (absolute state_file
  # defaulted in, because a relative one would resolve next to the
  # read-only store config).
  collectConfigFile = import ./collector-config.nix {
    inherit pkgs lib;
    config = cfg.config;
    configFile = cfg.configFile;
    stateFile = cfg.stateFile;
  };

  configPath = "${config.xdg.configHome}/mem2-collect/mem2-collect.yaml";

  guiWrapped = import ./gui-wrapper.nix {
    inherit pkgs lib;
    package = cfg.package;
    configPath = configPath;
    readOnlyConfig = hasDeclarativeConfig;
    inherit (cfg)
      quitOnClose
      disableAutomaticUpdates
      extraPackages
      apiKeyFile
      ;
  };
in
{
  options.services.mem2-collect-gui = import ./gui-options.nix {
    inherit lib;
    stateFileDefault = "${config.xdg.configHome}/mem2-collect/mem2-collect.state.json";
    packageModule = "homeModules.default";
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        home.packages = [ guiWrapped ];

        assertions = [
          {
            assertion = !(cfg.config != null && cfg.configFile != null);
            message = "services.mem2-collect-gui requires at most one of configFile and config.";
          }
        ];
      }
      (lib.mkIf hasDeclarativeConfig {
        xdg.configFile."mem2-collect/mem2-collect.yaml".source = collectConfigFile;
      })
    ]
  );
}
