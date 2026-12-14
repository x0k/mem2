# Shared mem2-collect.yaml generation for the NixOS daemon module
# (nix/module.nix) and the home-manager daemon/GUI modules
# (nix/home-daemon.nix, nix/home-gui.nix): every front-end takes the
# same declarative `config` attribute set, so the rendering lives in
# exactly one place and the front-ends cannot drift apart.
{
  pkgs,
  lib,
  config,
  configFile,
  stateFile,
}:
if configFile != null then
  configFile
else if config != null then
  (pkgs.formats.yaml { }).generate "mem2-collect.yaml" (
    config
    // lib.optionalAttrs (!(config ? state_file)) {
      state_file = stateFile;
    }
  )
else
  # (Callers assert the exactly-one-of rule for enabled
  # configurations; throwing here keeps direct unit evaluation
  # readable too.)
  throw "mem2-collect requires exactly one of configFile and config."
