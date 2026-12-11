---
title: Backup, upgrades and moving
description: Keep a copy of your archive, update mem2 safely, and know what cannot be carried over.
---

## Backing up

Your memories live in one database, so a backup is a copy of that database.

- **SQLite (the default):** stop mem2 and copy its database file
  (`data/mem2.db`, plus any `-wal` and `-shm` files next to it). To back up
  while mem2 is running, use
  `sqlite3 data/mem2.db ".backup 'mem2-backup.db'"`.
- **Docker:** back up the `mem2-data` volume — or stop the container and copy
  the database file out of it.
- **Postgres** (only if you chose it at install time): use `pg_dump`.

Keep at least one backup from *before* an upgrade, somewhere other than the
server itself.

## Upgrading

1. Stop mem2 and take a backup (above).
2. Replace the binary, or pull and recreate the Docker container with the new
   version.
3. Start mem2. It updates its own database to the new version on startup —
   there is nothing else to run.

Do not run an older version against a database a newer version has already
upgraded: mem2 will refuse to start rather than risk your archive, which is
your cue to restore the pre-upgrade backup or use the newer version. Release
archives on GitHub include a `SHA256SUMS` file if you want to verify a
download before running it.

## What does not carry over

- **The embedding model.** An archive is tied to the model that created its
  meaning-based search data. Changing `EMBED_MODEL` or `EMBED_DIM` requires
  a fresh archive; plan accordingly before experimenting.
- **Moving between database backends.** An SQLite archive cannot be
  converted to Postgres (or back) with a built-in tool. Choose the backend
  before you start capturing.
- **Extension settings** live in your browser profile. Use the extension's
  **Settings → Backup** tab to move them to another profile or machine (the
  API key is deliberately excluded and must be entered again).
