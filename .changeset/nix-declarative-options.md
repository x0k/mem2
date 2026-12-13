---
default: patch
---

# Single `config` option for both NixOS services

Both services in the exported NixOS module now take one declarative `config` option that mirrors each program's native configuration instead of a layer of typed mirror options: `services.mem2-collect.config` is the `mem2-collect.yaml` shape rendered verbatim to YAML (renamed from `settings`, which still works as an alias), and `services.mem2.config` is the server environment as an attribute set of variables (strings, integers or booleans) emitted as `Environment=` entries, with secrets staying in `environmentFile` and `MEM2_ADDR`/`MEM2_DB`/`RUST_LOG` reserved to the structural `address`/`database`/`logLevel` options. The collector additionally gains `extraPackages`, putting declared external programs (yt-dlp, ffmpeg, poppler-utils, tesseract, …) on the service PATH for the `tools.commands` templates in `config`. Defaults are unchanged. Docs for both services updated.
