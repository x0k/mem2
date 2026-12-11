---
default: patch
---

# Documentation rewritten for end users

The docs site is rebuilt around using mem2 — getting started, capturing,
searching, retention, settings and API keys, scripts, backup and upgrades,
troubleshooting, and a changelog page rendered from `CHANGELOG.md` — replacing
the developer-oriented architecture, API, benchmark, configuration,
deployment, development, and releases pages. The site logo now appears in the
header and splash hero, internal links use the constant `/mem2` base in dev
and production, and the `starlight-links-validator` and `starlight-llms-txt`
plugins validate links and publish `llms.txt` files. The root and browser
extension READMEs are shortened to match.
