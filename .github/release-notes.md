## Upgrade notes

**Back up before upgrading.** A newer schema may not be readable by an older
binary.

SQLite (the default):

```sh
# Stop mem2, then copy the database and any WAL/SHM sidecars.
cp data/mem2.db mem2-backup.db
cp data/mem2.db-wal mem2-backup.db-wal 2>/dev/null || true
cp data/mem2.db-shm mem2-backup.db-shm 2>/dev/null || true

# Or, with the sqlite3 CLI available, take a consistent online backup:
sqlite3 data/mem2.db ".backup 'mem2-backup.db'"
```

Postgres:

```sh
pg_dump --format=custom --file=mem2-backup.dump "$MEM2_DATABASE_URL"
# Restore with:
# pg_restore --clean --if-exists --dbname="$MEM2_DATABASE_URL" mem2-backup.dump
```

With Docker, back up the `/data` volume for SQLite or the Postgres database
itself. Replacing the image is not a backup.

### What runs at startup

- **Backend migrations.** Both backends apply the ordered schema migrations
  contained in the binary before serving requests, each in a transaction. SQLite
  records the version in `PRAGMA user_version` and `meta`; Postgres uses
  `__mem2_migrations`. A database newer than the binary understands makes
  startup fail instead of guessing. `/health` reports `schema_version`.
- **Postgres extensions.** Postgres migrations run
  `CREATE EXTENSION IF NOT EXISTS vector, pg_trgm`; the connecting role must be
  allowed to do that.
- **Auth.** There is no separate auth migration: `MEM2_AUTH_MODE` and its
  settings are read from the environment at startup. Users, sessions and API
  keys live in the same schema, so a backend migration covers them. In `static`
  mode, changing `MEM2_TOKEN` invalidates existing browser sessions.
- **Tags.** The tag queue and `document_tag` are part of the same schema
  migration. At startup, chunks and tag jobs left `running` by a crash are
  requeued; a recapture preserves `kind = 'user'` tags.

Backend, auth, tag and migration changes use the `backend` change type;
configuration changes use `config`, and breaking changes use `major`. Each has
its own heading in the changelog above.
