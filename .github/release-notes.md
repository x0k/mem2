## Upgrade notes

**Back up before upgrading.** A newer schema may not be readable by an older binary, and mem2 refuses to start against a database newer than it understands — restoring the pre-upgrade backup (or using the newer binary) is the way back.

SQLite (the default `data/mem2.db`, or `$MEM2_DB`; `/data/mem2.db` in Docker):

```sh
# Stop mem2, then copy the database and any WAL/SHM sidecars.
cp data/mem2.db mem2-backup.db
cp data/mem2.db-wal mem2-backup.db-wal 2>/dev/null || true
cp data/mem2.db-shm mem2-backup.db-shm 2>/dev/null || true

# Or, with the sqlite3 CLI available, take a consistent online backup while
# mem2 is running:
sqlite3 data/mem2.db ".backup 'mem2-backup.db'"
```

Postgres (`MEM2_DB_BACKEND=postgres`):

```sh
# Use the connection URL mem2 itself uses (from your .env/environment —
# export it first if your shell does not already have it):
pg_dump --format=custom --file=mem2-backup.dump "$MEM2_DATABASE_URL"
# Restore with:
# pg_restore --clean --if-exists --dbname="$MEM2_DATABASE_URL" mem2-backup.dump
```

With Docker, back up the `/data` volume for SQLite or the Postgres database itself. Replacing the image is not a backup. See [Backup, upgrades and moving](https://x0k.github.io/mem2/backup/) for the full procedure.

### What runs at startup

- **Backend migrations.** Both backends apply the ordered schema migrations contained in the binary before serving requests, in a single transaction. SQLite records the version in `PRAGMA user_version` and `meta`; Postgres uses `__mem2_migrations` (and `meta`). A database newer than the binary understands makes startup fail instead of guessing. `/health` reports `schema_version`.
- **Postgres extensions.** When migrations are pending, Postgres enables `pg_trgm` and `vector` (`CREATE EXTENSION IF NOT EXISTS`); the connecting role must be allowed to do that.
- **Embedding model.** Startup checks the stored `embedding_model`/`embedding_dim` against `EMBED_MODEL`/`EMBED_DIM` and refuses to start on a mismatch. There is no re-embedding command: changing either requires a fresh database.
- **Auth.** There is no separate auth migration: `MEM2_AUTH_MODE` (`static`, `oidc` or `forward-auth`) and its settings are read from the environment at startup. Users, sessions and API keys live in the same schema, so a backend migration covers them. In `static` mode, changing `MEM2_TOKEN` invalidates existing browser sessions.
- **Background jobs.** Chunks and document jobs (`summary`, `categorize`) left `running` by a crash are requeued at startup so they are picked up again. Category labels (`document_category`) are replaced wholesale when a recapture refreshes a document and its categorize job reruns.
