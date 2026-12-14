# Home-manager modules for mem2: the desktop GUI
# (`services.mem2-collect-gui`, nix/home-gui.nix) and systemd user
# services for the server (`services.mem2`, nix/home-server.nix) and
# the collector daemon (`services.mem2-collect`,
# nix/home-daemon.nix) — the home-manager counterparts of the NixOS
# module in nix/module.nix, sharing its declarative `config`
# options and config generation (nix/collector-config.nix,
# nix/server-environment.nix).
{ lib, ... }:
{
  imports = [
    ./home-gui.nix
    ./home-server.nix
    ./home-daemon.nix
  ];
}
