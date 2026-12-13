---
default: patch
---

# Release pipeline fixes: Docker images and versioned artifact names

The `mem2-collect` full image now extends the lite image's base stage instead of repeating it, so both variants share the same user, certificates and entrypoint definition (the images' contents are unchanged). The lite image also installs `adduser` explicitly now, fixing a build failure that surfaced in the 0.2.0 release, where the slim base had no such tool.

Desktop GUI and Android builds now take their version from the release itself: the Tauri crate, the collector-gui package and Android's `versionName` are bumped by knope with every release, so bundle filenames (for example `mem2-collect_0.2.1_amd64.deb`) and the Android version match the release instead of stale 0.1.x identifiers.

Releases are now published from a draft: the desktop GUI builds attach to the draft in parallel with the other platform payloads, and the release only becomes public once every asset — including the GUI bundles and updater manifest — is attached, so a GUI build failure no longer leaves a partial public release.
