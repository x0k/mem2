# `Environment=` entries from a mem2 server `config` attribute set:
# keys are environment variable names verbatim, values are stringified
# (booleans become 1/0, which the server's boolean parser accepts;
# note Nix's `toString false` is "" so booleans are handled
# explicitly). Shared by the NixOS module (nix/module.nix) and the
# home-manager user-service module (nix/home-server.nix) so both
# render the server `config` option identically.
{ lib, config }:
lib.mapAttrsToList (
  name: value:
  "${name}=${if builtins.isBool value then (if value then "1" else "0") else toString value}"
) config
