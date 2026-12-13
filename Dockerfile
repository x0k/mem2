# syntax=docker/dockerfile:1

# The SPA is built with Node and then embedded into the Rust binary by
# server/build.rs. Keeping it in its own stage means pnpm dependencies are cached
# separately from Cargo's, and the runtime image still contains one process and no
# assets.
FROM node:26-trixie-slim AS web

WORKDIR /src
RUN npm install -g pnpm@12.9.0
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY web/package.json ./web/
COPY ui/package.json ./ui/
RUN pnpm install --frozen-lockfile
COPY web ./web
COPY ui ./ui
RUN pnpm --filter mem2-web run check && pnpm --filter mem2-web run build

# Build a release binary against Debian trixie's glibc. The runtime is the
# matching distroless image: glibc and libgcc_s are present, but there is no
# shell, package manager or curl.
FROM rust:1.99-slim-trixie AS build

WORKDIR /src

# Bundled SQLite and the sqlite-vec amalgamation are compiled by `cc`, so the
# builder needs a C toolchain. Nothing here is linked into the runtime image.
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential \
    && rm -rf /var/lib/apt/lists/*

# Compile dependencies in their own layer. A stub `main` is enough for Cargo to
# resolve and build everything in Cargo.lock; the real source replaces it below,
# so only the mem2 crate itself is rebuilt when the code changes.
COPY Cargo.toml Cargo.lock ./
COPY server/Cargo.toml ./server/Cargo.toml
COPY collector/Cargo.toml ./collector/Cargo.toml
COPY collector-gui/src-tauri/Cargo.toml ./collector-gui/src-tauri/Cargo.toml
COPY urlcanon/Cargo.toml ./urlcanon/Cargo.toml
COPY urlcanon/src ./urlcanon/src
# The GUI crate is a workspace member but never built here; stub its targets
# so Cargo can resolve the workspace. The stub stays in place for the real
# build below (removing it would break resolution again).
RUN mkdir -p server/src collector/src collector-gui/src-tauri/src \
    && printf 'fn main() {}\n' > server/src/main.rs \
    && printf 'fn main() {}\n' > collector/src/main.rs \
    && printf '' > collector/src/lib.rs \
    && printf 'fn main() {}\n' > collector-gui/src-tauri/src/main.rs \
    && printf '' > collector-gui/src-tauri/src/lib.rs \
    && cargo build --release --locked --bin mem2 \
    && rm -rf server/src collector/src

COPY server/build.rs ./server/
COPY server/src ./server/src
# Workspace member manifests must exist for Cargo to resolve the server
# build; the collector sources themselves are not compiled into this image.
COPY collector/src ./collector/src
# build.rs embeds this directory with include_bytes!, so the SPA must exist
# before the real (non-stub) Cargo build below.
COPY --from=web /src/web/dist ./web/dist
RUN cargo build --release --locked --bin mem2 \
    && mkdir -p /data \
    && chown 10001:10001 /data

# cc-debian13 is the Debian 13 variant with glibc and libgcc_s. It already
# includes ca-certificates and tzdata, so HTTPS calls work without a package
# manager. There is no shell: the health check must use the exec form below.
#
# The runtime configuration lives in a base stage so the source-built image and
# the release image cannot drift; they differ only in where mem2 comes from.
FROM gcr.io/distroless/cc-debian13 AS runtime-base

# Numeric uid/gid: distroless has no useradd, and the image does not need a
# /etc/passwd entry for the service.
USER 10001:10001

# Listen on all interfaces inside the container; publish it on the host with
# `-p 127.0.0.1:8799:8799` and put TLS in front. MEM2_TOKEN is required at run
# time and is deliberately not baked into the image.
ENV MEM2_ADDR=0.0.0.0:8799 \
    MEM2_DB=/data/mem2.db

EXPOSE 8799

HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/mem2", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/mem2"]

# Release image: assemble the binaries the `binaries` job already built for each
# platform, so the multi-arch build never compiles Rust under QEMU. The release
# workflow builds this target explicitly.
FROM runtime-base AS runtime-prebuilt
ARG TARGETARCH
COPY --chown=10001:10001 docker/release/linux/${TARGETARCH}/mem2 /usr/local/bin/mem2
COPY --chown=10001:10001 docker/release/data /data
WORKDIR /data

# Default target: build from source, so `docker build .` stays self-contained.
FROM runtime-base AS runtime-source
COPY --from=build /src/target/release/mem2 /usr/local/bin/mem2
COPY --from=build --chown=10001:10001 /data /data
WORKDIR /data
