---
title: Getting started
description: Install mem2, sign in, and save your first page.
---

mem2 runs as one small program on your own machine. It serves both the web
app and the API from one address — `http://127.0.0.1:8799` by default — and
stores everything in one database file.

## Before you start

You need one secret: the sign-in token.

```sh
openssl rand -hex 16   # generates a token
```

Keep it somewhere safe. You will use it to sign in to the web app and to
create API keys for the browser extension and scripts.

## Option 1: Docker

Pull the published image and run it with a named volume for your archive:

```sh
docker run -d --name mem2 \
  -p 127.0.0.1:8799:8799 \
  -v mem2-data:/data \
  -e MEM2_TOKEN=<your-token> \
  -e MEM2_ADDR=0.0.0.0:8799 \
  -e MEM2_DB=/data/mem2.db \
  ghcr.io/x0k/mem2:latest
```

Replace `latest` with a version number (for example `0.1.0`) if you want an
upgrade to happen only when you decide it should.

## Option 2: a downloaded binary or a build from source

On the [GitHub Releases page](https://github.com/x0k/mem2/releases) you will
find a Linux archive for your machine (x86_64 or arm64). Unpack it, create a
`.env` file next to the binary, and run it:

```sh
# .env — keep this file private
MEM2_TOKEN=<your-token>
```

```sh
./mem2
```

Building from a checkout works too, and needs [Nix](https://nixos.org/download/):

```sh
nix build path:.#default
cp .env.example .env   # then set MEM2_TOKEN (and optionally OPENAI_API_KEY)
./result/bin/mem2
```

## Option 3: NixOS

If you run NixOS, the flake provides a service module:

```nix
services.mem2 = {
  enable = true;
  environmentFile = "/etc/mem2/env"; # mode 600, secrets only: MEM2_TOKEN, OPENAI_API_KEY
  config = {
    MEM2_TITLE = "mem2";
    OPENAI_BASE_URL = "https://api.openai.com/v1";
    EMBED_MODEL = "bge-m3";
    # MEM2_AUTH_MODE = "oidc"; # + MEM2_OIDC_ISSUER / _AUDIENCE / _CLIENT_ID
  };
};
```

`config` is the server's environment, verbatim: keys are variable
names (see `.env.example` for the full list), values are strings,
integers or booleans, emitted as `Environment=` entries. Secrets stay
in the environment file, never in this expression. (`address`,
`database` and `logLevel` remain separate options because the module
itself needs them for the firewall port, state directory and logging.)

The same flake also packages the headless collector daemon and its
service (`services.mem2-collect`, fed by an environment file holding
`MEM2_API_KEY`) — see [Files, mail and feeds](/collector/#running-it-as-a-service).
The desktop GUI takes the same declarative collector `config` too:
`services.mem2-collect-gui` in the NixOS module, or
`inputs.mem2.homeModules.default` under home-manager, which also
provides the server and daemon as systemd user services — see
[Desktop app](/desktop/#declarative-config-with-nix).

## Optional: an AI provider

mem2 works without any AI provider: capture and exact-word search are fully
local. If you set `OPENAI_API_KEY` (and optionally `OPENAI_BASE_URL` for any
OpenAI-compatible service), you also get:

- search by meaning, not just by matching words;
- a one-line summary of each memory;
- web results on the search page (Discover);
- smarter automatic-capture decisions in the browser extension.

One thing to know upfront: the embedding model is chosen when your archive is
first created and cannot be changed later. If you pick a different model, you
start a fresh archive. See [Settings](/settings/) for the few options most
people ever touch.

## Sign in and save your first page

1. Open `http://127.0.0.1:8799` and sign in with your token.
2. Use the **Capture** page to paste any text — a note, an article excerpt, a
   recipe. It is now stored and searchable.
3. Next, install the [browser extension](/capturing/) so pages save
   themselves while you read.

## Reaching mem2 from another device

By default mem2 only listens on your own machine, which is the safe setup for
a personal archive. To use it from a phone or another computer, put it behind
an HTTPS reverse proxy (for example Caddy, Nginx, or Traefik in front of
Docker) and use the proxy's address. Avoid exposing a plain-HTTP address: your
token and captured pages would travel unencrypted, and browsers will not keep
you signed in over plain HTTP either.
