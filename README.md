# mem2

A private, searchable second memory for the pages you read and the videos
you watch. Run it on your own machine: one small program, one database file,
no account with anyone else.

The browser extension saves worth-keeping pages and video transcripts
automatically as you browse — no clipping by hand — and scripts or the web
app's Capture page can save things manually. mem2 never fetches pages
itself, so what you saved stays searchable even after the original page
changes or disappears. Search finds things by exact words, by meaning, or
both.

## Quick start

You need a Docker installation, or [Nix](https://nixos.org/download/):

```sh
# Docker (first generate a sign-in token and keep it):
openssl rand -hex 16
docker run -d --name mem2 \
  -p 127.0.0.1:8799:8799 \
  -v mem2-data:/data \
  -e MEM2_TOKEN=<paste-the-token-here> \
  -e MEM2_ADDR=0.0.0.0:8799 \
  -e MEM2_DB=/data/mem2.db \
  ghcr.io/x0k/mem2:latest

# …or from a checkout, with Nix:
nix build path:.#default
cp .env.example .env        # set MEM2_TOKEN (and optionally OPENAI_API_KEY)
./result/bin/mem2
```

Then open <http://127.0.0.1:8799>, sign in with your token, and save
something with the **Capture** page. Setting `OPENAI_API_KEY` additionally
enables meaning-based search, summaries, and web results; without it,
capture and exact-word search still work entirely locally.

## The browser extension

The **mem2 Capture** extension (Chromium and Firefox, built from one source
tree) saves pages automatically as you read, or on demand from its popup,
the right-click menu, or a keyboard shortcut — including YouTube transcripts
and passages you highlight. Builds are in the
[GitHub releases](https://github.com/x0k/mem2/releases); see
[`extension/README.md`](extension/README.md) to install and connect it.

## Documentation

The user guide lives in [`docs/`](docs) — installation, capturing,
searching, retention, keys, backup, and troubleshooting. Preview it with
`pnpm --filter mem2-docs run dev`.

For building a client, your running instance serves its own API reference at
`/openapi.json`.

## License

MIT. See [`LICENSE`](LICENSE).
