# syntax=docker/dockerfile:1.7
#
# Jammie: one image, one process. The web client is embedded in the server binary.
#   docker build -t jammie .
#   docker run -p 8080:8080 -v jammie-data:/data -v jammie-cache:/cache jammie
# See docs/DEPLOYMENT.md.

ARG RUST_VERSION=1.100.1
ARG NODE_VERSION=24
ARG DEBIAN=trixie

# ---------------------------------------------------------------------------------------------
# Web client
# ---------------------------------------------------------------------------------------------
FROM node:${NODE_VERSION}-${DEBIAN}-slim AS web
WORKDIR /web
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml ./
RUN --mount=type=cache,id=pnpm,target=/root/.local/share/pnpm/store pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

# ---------------------------------------------------------------------------------------------
# Server (dependency layer cached with cargo-chef)
# ---------------------------------------------------------------------------------------------
FROM rust:${RUST_VERSION}-slim-${DEBIAN} AS chef
# No extra packages: the only C code (bundled SQLite, ring) builds with the image's gcc.
RUN cargo install cargo-chef --locked
WORKDIR /src

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build
COPY --from=planner /src/recipe.json recipe.json
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git,sharing=locked \
    cargo chef cook --release --locked -p jammie-server --recipe-path recipe.json
# Only what the Rust build reads, so edits to docs, scripts, deploy or web sources (the
# latter arrive via web/dist) don't invalidate the workspace compile below.
COPY .cargo .cargo
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
COPY --from=web /web/dist web/dist
# Parallel jobs for the workspace crates. The jobserver also caps rustc's codegen threads,
# so -j1 leaves a core idle. The server crate peaks near 2 GB in release mode; builders with
# little RAM (the 4 GB arm64 nodes, see scripts/deploy/build.sh) pass a small value.
# Declared here so changing it keeps the dependency layer above cached.
ARG CARGO_JOBS
RUN --mount=type=cache,id=cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=cargo-git,target=/usr/local/cargo/git,sharing=locked \
    cargo build --release --locked ${CARGO_JOBS:+-j $CARGO_JOBS} -p jammie-server \
 && cp target/release/jammie /jammie

# ---------------------------------------------------------------------------------------------
# Runtime: ffmpeg for analysis/transcoding, yt-dlp (+ deno, which YouTube extraction needs)
# ---------------------------------------------------------------------------------------------
FROM debian:${DEBIAN}-slim AS runtime
ARG TARGETARCH
ARG YTDLP_VERSION=latest
ARG DENO_VERSION=v2.5.6
RUN apt-get update \
 && apt-get install -y --no-install-recommends ffmpeg ca-certificates tini curl unzip \
 && case "${TARGETARCH:-amd64}" in \
      amd64) ytdlp=yt-dlp_linux; deno=x86_64-unknown-linux-gnu ;; \
      arm64) ytdlp=yt-dlp_linux_aarch64; deno=aarch64-unknown-linux-gnu ;; \
      *) echo "unsupported arch ${TARGETARCH}" && exit 1 ;; \
    esac \
 && if [ "$YTDLP_VERSION" = latest ]; then url="https://github.com/yt-dlp/yt-dlp/releases/latest/download/$ytdlp"; \
    else url="https://github.com/yt-dlp/yt-dlp/releases/download/$YTDLP_VERSION/$ytdlp"; fi \
 && curl -fsSL -o /usr/local/bin/yt-dlp "$url" && chmod 0755 /usr/local/bin/yt-dlp \
 && curl -fsSL -o /tmp/deno.zip "https://github.com/denoland/deno/releases/download/${DENO_VERSION}/deno-${deno}.zip" \
 && unzip -q /tmp/deno.zip -d /usr/local/bin && chmod 0755 /usr/local/bin/deno && rm /tmp/deno.zip \
 && apt-get purge -y unzip && apt-get autoremove -y && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home-dir /data --shell /usr/sbin/nologin jammie \
 && mkdir -p /data /cache && chown jammie:jammie /data /cache

COPY --from=build /jammie /usr/local/bin/jammie

ENV JAMMIE_LISTEN=0.0.0.0:8080 \
    JAMMIE_DATA_DIR=/data \
    JAMMIE_CACHE_DIR=/cache \
    JAMMIE_YTDLP=/usr/local/bin/yt-dlp \
    JAMMIE_YTDLP_AUTO_UPDATE=true \
    JAMMIE_LOG_FORMAT=json

USER 10001:10001
VOLUME ["/data", "/cache"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s CMD curl -fsS http://127.0.0.1:8080/healthz || exit 1
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/jammie"]
CMD ["serve"]
