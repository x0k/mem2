# mem2-collect: the user-hosted collector daemon. Unlike the mem2 server
# image, this one is *supposed* to touch your files, mail and feeds — from
# the machine that owns them — and post extracted text to your server.
#
# Build:  docker build -f collector/Dockerfile -t mem2-collect .
# Run:    docker run -d --name mem2-collect \
#           -v /path/to/collect.yaml:/config/collect.yaml:ro \
#           -v /path/to/state:/state \
#           -v /home/you/Documents:/sources/documents:ro \
#           -v /home/you/Mail:/sources/mail:ro \
#           --network host mem2-collect
# (state_file in the config should point at /state/mem2-collect.state.json;
# host networking so it can reach a loopback mem2 server and IMAP/feeds.)

FROM rust:1.99-slim-trixie AS build
WORKDIR /src
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential \
    && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY collector/Cargo.toml ./collector/Cargo.toml
COPY server/Cargo.toml ./server/Cargo.toml
COPY collector-gui/src-tauri/Cargo.toml ./collector-gui/src-tauri/Cargo.toml
COPY urlcanon/Cargo.toml ./urlcanon/Cargo.toml
COPY urlcanon/src ./urlcanon/src
# The GUI crate is a workspace member but never built here; stub its targets
# so Cargo can resolve the workspace. The stub stays in place for the real
# build below (removing it would break resolution again).
RUN mkdir -p server/src collector/src collector-gui/src-tauri/src \
    && printf 'fn main() {}\n' > server/src/main.rs \
    && printf '' > server/src/lib.rs \
    && printf 'fn main() {}\n' > collector/src/main.rs \
    && printf '' > collector/src/lib.rs \
    && printf 'fn main() {}\n' > collector-gui/src-tauri/src/main.rs \
    && printf '' > collector-gui/src-tauri/src/lib.rs \
    && cargo build --release --locked --bin mem2-collect \
    && rm -rf server/src collector/src
COPY collector/src ./collector/src
# The server crate is another workspace member: Cargo needs its targets to
# exist to resolve the workspace, even though only mem2-collect is built.
COPY server/src ./server/src
# touch: files copied from the build context can carry mtimes older than
# the stub-build artifacts, which Cargo would otherwise call "fresh" and
# silently reuse the stub main().
RUN touch collector/src/*.rs \
    && cargo build --release --locked --bin mem2-collect

# Two image variants, published by the release workflow:
#   lite  — slim base only, no external tool binaries. Pure-Rust paths
#           (lopdf, EPUB/DOCX, mail, feeds, chats, bookmarks) work;
#           OCR/transcription/yt-dlp capabilities are unavailable unless
#           you mount your own binaries and configure them.
#   full  — (default) lite plus poppler/tesseract/ocrmypdf/qpdf/ffmpeg
#           and the pinned standalone yt-dlp binary (trixie's apt
#           yt-dlp is years stale and cannot extract current formats).
#           Capabilities still must be configured explicitly; nothing is
#           auto-detected.
# Each variant has source-built and prebuilt (release-binary) stages so
# the locally built and published images cannot drift.
FROM debian:trixie-slim AS runtime-lite-base
RUN apt-get update \
    && apt-get install -y --no-install-recommends adduser ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && adduser --disabled-password --uid 10001 mem2collect
USER mem2collect
ENTRYPOINT ["/usr/local/bin/mem2-collect"]
CMD ["--config", "/config/collect.yaml"]

FROM runtime-lite-base AS runtime-lite-prebuilt
ARG TARGETARCH
COPY --chown=10001:10001 docker/release-collect/linux/${TARGETARCH}/mem2-collect /usr/local/bin/mem2-collect

FROM runtime-lite-base AS runtime-lite-source
COPY --from=build /src/target/release/mem2-collect /usr/local/bin/mem2-collect

# Full extends the lite base (ca-certificates, the mem2collect user and the
# entrypoint are inherited, not repeated) and adds the external tools. The
# lite layer removed the apt lists, so update again before installing; and
# lite's USER is inherited too, so switch back to root for the install.
FROM runtime-lite-base AS runtime-full-base
ARG YTDLP_VERSION=2026.12.06
ARG YTDLP_SHA256_AMD64=babeaad74de6d6457ea026b3934fff8de57e0d65a353d93895957af07c427046
ARG YTDLP_SHA256_ARM64=08f4e51c5b8ed97db1a9ee4b0a30d4865472223f8ebb8684dc343f726e2cac31
USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        curl poppler-utils tesseract-ocr ocrmypdf qpdf ffmpeg \
    && case "$(uname -m)" in \
         x86_64) asset=yt-dlp_linux; sha="$YTDLP_SHA256_AMD64" ;; \
         aarch64) asset=yt-dlp_linux_aarch64; sha="$YTDLP_SHA256_ARM64" ;; \
         *) echo "unsupported arch $(uname -m)" >&2; exit 1 ;; \
       esac \
    && curl -fsSL -o /usr/local/bin/yt-dlp \
        "https://github.com/yt-dlp/yt-dlp/releases/download/${YTDLP_VERSION}/${asset}" \
    && echo "${sha}  /usr/local/bin/yt-dlp" | sha256sum -c - \
    && chmod +x /usr/local/bin/yt-dlp \
    && rm -rf /var/lib/apt/lists/*
USER mem2collect

# Release image: assemble the binary the `binaries` job already built, so
# the multi-arch publish never compiles Rust under QEMU.
FROM runtime-full-base AS runtime-prebuilt
ARG TARGETARCH
COPY --chown=10001:10001 docker/release-collect/linux/${TARGETARCH}/mem2-collect /usr/local/bin/mem2-collect

# Default target: build from source, so `docker build -f collector/Dockerfile .`
# stays self-contained.
FROM runtime-full-base AS runtime-source
COPY --from=build /src/target/release/mem2-collect /usr/local/bin/mem2-collect
