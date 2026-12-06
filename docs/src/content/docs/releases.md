---
title: Releases
description: "Versioning with Knope, release artifacts, the changelog and upgrade backups."
---

mem2 uses [Semantic Versioning](https://semver.org/): `MAJOR.MINOR.PATCH`.
Before `1.0`, the minor digit changes only for breaking releases; every breaking
change is marked in the release notes. Release tags are `vX.Y.Z`.

One version covers the server, SPA, documentation and browser extension.
[Knope](https://knope.tech/) lists all seven versioned files in `knope.toml` and
fails when they drift:

```sh
pnpm run release:check          # same thing CI runs
```

The release workflow also refuses a tag whose version does not match
`package.json` or has no `CHANGELOG.md` section.

## Recording a change

Add a change file in the same pull request as the change:

```sh
pnpm run release:document
```

Choose the change type and write a short summary. Knope creates a Markdown file
in `.changeset/`; commit it with the change. You can add as much detail below the
heading as the change needs.

The type controls both the version bump and the changelog section:

| Type | Changelog section | Bump before `1.0` | Bump from `1.0` |
| --- | --- | --- | --- |
| `major` | Breaking Changes | minor | major |
| `minor` | Features | patch | minor |
| `patch` | Fixes | patch | patch |
| `config` | Configuration and environment | patch | patch |
| `backend` | Backend, auth and migrations | patch | patch |

A change file looks like this:

```markdown
---
default: major
---

# Remove the legacy token query parameter

Use the `Authorization` header or a session cookie instead.
```

`default` is the package key for this single-package repository. When several
change files are pending, Knope uses the most severe type for the version and
lists every entry under its own section. Be explicit when a pull request makes a
migration or configuration change.

## Preparing a release

```sh
pnpm run release:prepare
```

This reads and deletes the pending change files, writes the next `CHANGELOG.md`
section, bumps all seven manifests, and stages the result. Review the staged
diff, commit it and create the tag:

```sh
git diff --cached
git commit -m "release: vX.Y.Z"
pnpm run release:tag
git push origin main vX.Y.Z
```

The first release is the exception: there is no previous tag, so keep the
current version at `0.1.0` with

```sh
pnpm run release:prepare --override-version 0.1.0
```

and use the same commit, tag and push sequence. Later releases use the normal
command above.

The tag starts `.github/workflows/release.yml`. It runs `knope check --dry-run`,
verifies that the tag matches `package.json`, and verifies that `CHANGELOG.md`
has a section for this version. It then publishes:

| Asset | Contents |
| --- | --- |
| `mem2-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | Linux x86_64 binary, `README.md`, `LICENSE` |
| `mem2-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz` | Linux arm64 binary, `README.md`, `LICENSE` |
| `mem2-extension-X.Y.Z.zip` | the contents of `extension/dist/` |
| `mem2-extension-X.Y.Z.crx` | the same extension, signed with the release key |
| `SHA256SUMS` | checksums for every archive |
| `ghcr.io/x0k/mem2:X.Y.Z` | multi-arch container image (`linux/amd64`, `linux/arm64`) |

The container is also tagged `X.Y` and `X`; stable releases update `latest`.
Pre-release tags such as `v1.0.0-rc.1` do not.

Download `SHA256SUMS` with the archives and verify them:

```sh
sha256sum --check SHA256SUMS
```

## Browser extension

The release zip contains the unpacked MV3 extension files; it is not a Web
Store package. Unzip it, open `chrome://extensions`, enable **Developer mode**,
choose **Load unpacked**, and select the extracted directory.

For local development, build the extension and load `extension/dist/` directly:

```sh
pnpm install
pnpm --filter mem2-extension run build
```

The build writes the version from `extension/package.json` into the generated
manifest, so the loaded extension always matches the release version.

### Signed CRX

Each release also publishes `mem2-extension-X.Y.Z.crx`, signed with the
maintainer's RSA key. It is byte-for-byte the same extension as the zip and is
covered by `SHA256SUMS`. Chrome does not install an off-store CRX by opening it;
the CRX is for managed deployments that serve their own update manifest
(`update.xml`) through enterprise policy. Everyone else keeps using the zip.

The signing key lives in the `MEM2_CRX_PRIVATE_KEY` GitHub secret and is never in
the repository. To set it up:

```sh
openssl genrsa -out mem2-crx.pem 4096
# Store the contents of mem2-crx.pem in the GitHub secret, with the BEGIN/END lines.
```

Back the key up: the extension id is derived from it, and changing the key
changes the id, which breaks updates and loses extension storage for anyone who
already installed the CRX. The release workflow prints the id while signing; you
can also derive it locally:

```sh
node extension/scripts/crx.mjs public-key --key mem2-crx.pem
```

The workflow passes the matching public key to the build, so the zip and the CRX
share the same id and switching between them keeps settings.

## Changelog

`CHANGELOG.md` is written by `pnpm run release:prepare`. Knope turns the pending
change files into a version section, so the change files should read like
release notes, not like commit messages. Breaking changes, configuration
changes and backend/auth/tag/migration changes are called out under their own
headings.

Release notes on GitHub combine that section with
[`.github/release-notes.md`](https://github.com/x0k/mem2/blob/main/.github/release-notes.md),
which explains the startup migrations and the pre-upgrade backup.

## Upgrading

Back up before upgrading; a newer schema may not be readable by an older binary.

For SQLite, stop mem2 and copy `data/mem2.db` (plus any `-wal` and `-shm`
sidecars), or use `sqlite3 data/mem2.db ".backup 'mem2-backup.db'"` while it
runs. For Postgres, use `pg_dump --format=custom`. For Docker, back up the
`/data` volume or the Postgres database.

At startup both backends apply the schema migrations contained in the binary,
each in a transaction. SQLite records the version in `PRAGMA user_version` and
`meta`; Postgres uses `__mem2_migrations`. A database newer than the binary
understands makes startup fail. Postgres migrations also run
`CREATE EXTENSION IF NOT EXISTS vector, pg_trgm`.

Authentication has no separate migration: `MEM2_AUTH_MODE` and its settings are
read from the environment at startup, and users, sessions and API keys live in
the same schema. Tag jobs left `running` by a crash are requeued at startup;
manual `user` tags survive a recapture. `/health` reports the running
`schema_version`.
