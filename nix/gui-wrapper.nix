# The wrapped mem2-collect-gui package shared by the home-manager
# module (nix/home-gui.nix) and the NixOS module
# (nix/module.nix, `services.mem2-collect-gui`): launch flags,
# PATH for `tools.commands`, launch-time API key export and the
# MEM2_COLLECT_CONFIG pin, rendered in exactly one place.
{
  pkgs,
  lib,
  package,
  configPath ? null,
  readOnlyConfig ? false,
  quitOnClose ? false,
  disableAutomaticUpdates ? true,
  extraPackages ? [ ],
  apiKeyFile ? null,
}:
let
  launchFlags =
    lib.optional quitOnClose "--quit-on-close"
    ++ lib.optional disableAutomaticUpdates "--disable-automatic-updates"
    ++ lib.optional readOnlyConfig "--read-only-config";

  # One wrapProgram argument group per fragment; empty fragments
  # (unset features) drop out.
  fragments = lib.filter (fragment: fragment != "") [
    (lib.optionalString (launchFlags != [ ]) ''--add-flags "${lib.concatStringsSep " " launchFlags}"'')
    (lib.optionalString (extraPackages != [ ]) ''--prefix PATH : "${lib.makeBinPath extraPackages}"'')
    (lib.optionalString (
      apiKeyFile != null
    ) ''--run 'if [ -r ${apiKeyFile} ]; then export MEM2_API_KEY="$(cat ${apiKeyFile})"; fi' '')
    (lib.optionalString (configPath != null) ''--set-default MEM2_COLLECT_CONFIG "${configPath}"'')
  ];
  wrapArgs = lib.concatStringsSep " \\\n        " fragments;
in
pkgs.symlinkJoin {
  name = "mem2-collect-gui-wrapped";
  paths = [ package ];
  nativeBuildInputs = [ pkgs.makeWrapper ];
  postBuild = ''
    wrapProgram $out/bin/mem2-collect-gui${
      lib.optionalString (wrapArgs != "") " \\\n        " + wrapArgs
    }
  '';
}
