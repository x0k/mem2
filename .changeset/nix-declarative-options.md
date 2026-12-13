---
default: patch
---

# Typed declarative options for both NixOS services

The exported NixOS module (`nixosModules.default`) gains typed options for both services it defines, mirroring each program's own configuration instead of requiring free-form config dumps. `services.mem2` gains non-secret options covering authentication (static/OIDC/forward-auth), embeddings, title, limits, timeouts, sessions, summaries, categorization, capture decisions, consolidation, CORS origins and an `extraEnvironment` escape hatch, emitted as `Environment=` entries only when set (defaults unchanged; secrets such as `MEM2_TOKEN`/`OPENAI_API_KEY` stay in `environmentFile`). `services.mem2-collect` gains a `tools` option tree mirroring the collector's `tools:` YAML block 1:1 (per-capability `commands` templates with eval-time validation of capability names, `ocrMode`/`ocrBelowChars`, and `stt.*`), merged over `settings.tools`, plus `extraPackages` to declare the external programs (yt-dlp, ffmpeg, poppler-utils, tesseract, …) the templates invoke and put them on the service PATH. Docs for both services updated.
