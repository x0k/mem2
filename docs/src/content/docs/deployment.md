---
title: Deployment
description: "Run mem2 from a Nix build, a container, or the NixOS module."
---

mem2 is a single process with one SQLite file. It can run from a Nix
build, a container, or the NixOS module. In every case, keep the listener on
loopback and put TLS in front of it for remote access.

## Native binary

```sh
nix build path:.#default
cp .env.example .env        # set MEM2_TOKEN and OPENAI_API_KEY
./result/bin/mem2           # UI and API on http://127.0.0.1:8799
```

See [configuration](/configuration/) for the full environment.

## Docker

The image is a two-stage build: Rust compiles a release binary, and the runtime
is [`distroless/cc-debian12`](https://github.com/GoogleContainerTools/distroless)
— glibc, libgcc and CA certificates, but no shell, package manager or `curl`. It
runs as uid/gid `10001` and is about 31 MB.

```sh
docker build -t mem2 .

docker run -d --name mem2 \
  -p 127.0.0.1:8799:8799 \
  -v mem2-data:/data \
  --env-file .env \
  -e MEM2_ADDR=0.0.0.0:8799 \
  -e MEM2_DB=/data/mem2.db \
  mem2
```

Tagged releases are also published to `ghcr.io/x0k/mem2` for `linux/amd64` and
`linux/arm64`. Prefer a version tag such as `0.1.0` over `latest` for a
deployment you want to reproduce.

The image already sets `MEM2_ADDR=0.0.0.0:8799` and `MEM2_DB=/data/mem2.db`, but
`.env` from the repository sets both to host values, so the two `-e` flags above
override them. Drop those lines from your env file instead if you prefer. The
database lives in the `/data` volume; with a bind mount, make the directory
writable by uid `10001` (`chown 10001:10001 ./data`).

To use Postgres instead of the SQLite volume, point the container at a server
with the `pgvector` and `pg_trgm` extensions available:

```sh
docker run -d --name mem2 \
  -p 127.0.0.1:8799:8799 \
  --env-file .env \
  -e MEM2_ADDR=0.0.0.0:8799 \
  -e MEM2_DB_BACKEND=postgres \
  -e MEM2_DATABASE_URL=postgres://mem2:secret@db:5432/mem2 \
  mem2
```

The `/data` volume is not needed for the database in that mode, though the image
still declares it. An archive cannot be moved between SQLite and Postgres; pick
the backend before capturing. See
[configuration](/configuration/#database-backend).

In the default `static` auth mode `MEM2_TOKEN` is required; with
`MEM2_AUTH_MODE=oidc` or `forward-auth`, its own settings replace it. All
settings are read from the environment at run time, never baked into the image. Publish the port on loopback and put TLS in front, exactly
as for a native install. `docker inspect --format '{{.State.Health.Status}}' mem2`
reports the `/health` check, which runs `mem2 --healthcheck` inside the container.
The distroless runtime has no shell, so `docker exec mem2 sh` does not work; use
`docker logs mem2`, the API or `docker inspect` instead.

## NixOS

The flake exports `nixosModules.default`. Import it, then enable the service:

```nix
services.mem2 = {
  enable = true;
  environmentFile = "/etc/mem2/env"; # mode 600, contains MEM2_TOKEN and friends
};
```

The module sets `MEM2_ADDR` and `MEM2_DB`, creates `/var/lib/mem2` through
`StateDirectory`, runs under a dynamic user by default, and applies systemd
hardening. Other options include `address`, `database`, `user`, `group`,
`openFirewall` and `logLevel`; see
[`nix/module.nix`](https://github.com/x0k/mem2/blob/main/nix/module.nix).

For a version that tracks the package automatically, use the flake's NixOS
module rather than importing `nix/module.nix` directly.
