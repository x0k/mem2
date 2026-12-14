---
default: patch
---

# Declarative collector config for the desktop GUI in Nix

The desktop GUI can now be configured declaratively with the same
`config` option as the headless daemon: a NixOS
`services.mem2-collect-gui` option and a home-manager module
(`homeModules.default`) render `mem2-collect.yaml` from the
attribute set — generation shared with the daemon modules via
`nix/collector-config.nix` so the front-ends cannot drift — pin it
via `MEM2_COLLECT_CONFIG` and launch the GUI with
`--read-only-config` and (by default)
`--disable-automatic-updates`. `extraPackages` puts external
extraction programs on the GUI's PATH for `tools.commands`, and
`apiKeyFile` exports an API key file as `MEM2_API_KEY` at launch.
The home-manager module additionally provides `services.mem2` and
`services.mem2-collect` as systemd user services with their NixOS
counterparts' declarative `config` options. Without any module
system, the same setup is available by launching the package with
the flags (see the desktop docs).
