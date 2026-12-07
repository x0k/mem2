---
title: Releases
description: "Versioning with Knope, release artifacts, the changelog and upgrade backups."
---

mem2 uses [Semantic Versioning](https://semver.org/): `MAJOR.MINOR.PATCH`.
Before `1.0`, the minor digit changes only for breaking releases; every breaking
change is marked in the release notes. Release tags are `vX.Y.Z`.

One version covers the server, SPA, documentation and browser extension.
[Knope](https://knope.tech/) lists all eight versioned files in `knope.toml` and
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

Change files are normal Markdown, so you can hard-wrap paragraphs for review.
Before a release, Knope runs `scripts/normalize-changesets.mjs`, which joins
soft-wrapped prose so GitHub does not turn each source line into a hard break.
Run `pnpm run release:normalize` to apply the same formatting locally.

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

Change files on `main` open the release pull request for you.
`.github/workflows/prepare-release.yml` runs on every push, and when
`.changeset/` is not empty it bumps the version on a `release` branch, pushes
it, and opens or updates a pull request titled `chore: release X.Y.Z`.

The diff is only the new `CHANGELOG.md` section, the eight manifests and the
deleted change files; the PR body is the changelog entry. Review it like any
other pull request and merge it. Merging starts `.github/workflows/release.yml`,
which re-runs `knope check --dry-run`, verifies that `CHANGELOG.md` has a section
for the version, creates the `vX.Y.Z` tag at the merge commit, and publishes:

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

The documentation site is deployed to GitHub Pages from the released tag, after
the release completes, so the published pages always describe a released
version. The deployment is dispatched on `main` (the only branch the
`github-pages` environment allows) with the tag as its `ref` input. To publish a
documentation-only fix before the next release, run the **docs** workflow by
hand from the Actions tab.

Download `SHA256SUMS` with the archives and verify them:

```sh
sha256sum --check SHA256SUMS
```

The pull request is opened with the repository's `GITHUB_TOKEN`, so two one-time
settings are required:

- **Settings → Actions → General → Workflow permissions**: enable read and write
  permissions and **Allow GitHub Actions to create and approve pull requests**.
- The first CI run on the bot-created pull request starts in "approval required"
  state; approve it from the merge box, as with a pull request from a fork.

### Manual fallback

If Actions is unavailable, the same commands work locally for any release:

```sh
pnpm run release:prepare
git diff --cached
git commit -m "release: vX.Y.Z"
pnpm run release:tag
git push origin main vX.Y.Z
```

`release.yml` handles a tag push exactly like a merged release pull request,
except that it skips the tag creation step.

## Browser extension (mem2 Capture)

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

`CHANGELOG.md` is written by the release workflow (`knope prepare-release`).
Knope turns the pending change files into a version section, so the change
files should read like release notes, not like commit messages. Breaking
changes, configuration changes and backend/auth/tag/migration changes are
called out under their own headings. Each entry also links to the pull request,
commit and author that introduced it.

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
