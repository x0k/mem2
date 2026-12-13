---
default: patch
---

# Launch options to disable updates and lock the config read-only

The desktop GUI accepts `--disable-automatic-updates` (or `MEM2_GUI_DISABLE_AUTOMATIC_UPDATES=1`) to skip the automatic startup GitHub Releases check, for packaged installs managed by the OS package manager — a manual check and download from Settings remains available on request; and `--read-only-config` (or `MEM2_GUI_READ_ONLY_CONFIG=1`) to make the collector config non-editable in the app — the Collect page shows a read-only banner, source/settings/raw-YAML editors and the server URL are disabled, the add-source wizard cannot open, and the backend save commands refuse to write the config file. Collecting, search, file capture and storing the server API key in the OS keyring still work in read-only mode. Both flags follow the existing `--quit-on-close` launch-option pattern and are reported to the frontend through `app_info`.
