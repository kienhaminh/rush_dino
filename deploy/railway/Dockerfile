# syntax=docker/dockerfile:1

FROM docker.io/tailscale/tailscale:stable AS tailscale
FROM docker.io/litestream/litestream:0.3 AS litestream

FROM --platform=$BUILDPLATFORM lukemathwalker/cargo-chef:latest-rust-1-bookworm AS chef
WORKDIR /src

FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
ARG BUILDARCH
ARG TARGETARCH

# Keep opt-level=3 while disabling cross-crate LTO to avoid memory spikes and multi-minute relinks.
# Explicitly clear RUSTC_WRAPPER so .cargo/config.toml's sccache does not run in the container.
ENV CARGO_PROFILE_RELEASE_LTO=off \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
    RUSTC_WRAPPER="" \
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-fuse-ld=lld" \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-fuse-ld=lld"

RUN --mount=type=cache,id=rushdino-apt-cache-${BUILDARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=rushdino-apt-lists-${BUILDARCH},target=/var/lib/apt/lists,sharing=locked \
    set -eu; \
    rm -f /etc/apt/apt.conf.d/docker-clean; \
    pkgs="lld"; \
    if [ "${BUILDARCH}" != "${TARGETARCH}" ]; then \
        case "${TARGETARCH}" in \
            amd64) \
                rust_target="x86_64-unknown-linux-gnu"; \
                cross_pkg="gcc-x86-64-linux-gnu libc6-dev-amd64-cross"; \
                cross_prefix="x86_64-linux-gnu"; \
                ;; \
            arm64) \
                rust_target="aarch64-unknown-linux-gnu"; \
                cross_pkg="gcc-aarch64-linux-gnu libc6-dev-arm64-cross"; \
                cross_prefix="aarch64-linux-gnu"; \
                ;; \
            *) \
                echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; \
                exit 1; \
                ;; \
        esac; \
        pkgs="${pkgs} ${cross_pkg}"; \
    fi; \
    apt-get update; \
    apt-get install -y --no-install-recommends ${pkgs}; \
    if [ "${BUILDARCH}" != "${TARGETARCH}" ]; then \
        rustup target add "${rust_target}"; \
        ln -sf /usr/bin/ld.lld "/usr/bin/${cross_prefix}-ld.lld"; \
    fi

COPY --from=planner /src/recipe.json recipe.json

RUN --mount=type=cache,id=rushdino-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=rushdino-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=rushdino-target-${BUILDARCH}-${TARGETARCH},target=/src/target,sharing=locked \
    set -eu; \
    case "${TARGETARCH}" in \
        amd64) rust_target="x86_64-unknown-linux-gnu" ;; \
        arm64) rust_target="aarch64-unknown-linux-gnu" ;; \
        *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    if [ "${BUILDARCH}" != "${TARGETARCH}" ]; then \
        case "${TARGETARCH}" in \
            amd64) \
                export CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc; \
                export AR_x86_64_unknown_linux_gnu=x86_64-linux-gnu-ar; \
                export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc; \
                ;; \
            arm64) \
                export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc; \
                export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar; \
                export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc; \
                ;; \
        esac; \
    fi; \
    cargo chef cook --locked --release --target "${rust_target}" -p rushdino-cli --recipe-path recipe.json

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# rushdino-catalog embeds the user docs that the bots' app guide quotes.
COPY landing/content/docs ./landing/content/docs

RUN --mount=type=cache,id=rushdino-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=rushdino-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=rushdino-target-${BUILDARCH}-${TARGETARCH},target=/src/target,sharing=locked \
    set -eu; \
    case "${TARGETARCH}" in \
        amd64) rust_target="x86_64-unknown-linux-gnu" ;; \
        arm64) rust_target="aarch64-unknown-linux-gnu" ;; \
        *) echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    if [ "${BUILDARCH}" != "${TARGETARCH}" ]; then \
        case "${TARGETARCH}" in \
            amd64) \
                export CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc; \
                export AR_x86_64_unknown_linux_gnu=x86_64-linux-gnu-ar; \
                export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc; \
                ;; \
            arm64) \
                export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc; \
                export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar; \
                export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc; \
                ;; \
        esac; \
    fi; \
    cargo build --locked --release --target "${rust_target}" -p rushdino-cli; \
    mkdir -p /out; \
    cp "/src/target/${rust_target}/release/rushdino" /out/rushdino

FROM debian:bookworm-slim AS runtime

# ffmpeg (video frames, audio for transcription) and poppler-utils (PDF text and page images)
# let the server read attachments a model cannot take natively.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        ffmpeg \
        git \
        poppler-utils \
        ripgrep \
        tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --user-group --home-dir /data/home --no-create-home \
        --shell /bin/bash rushdino

# The server, and with it every bot's command, runs as this unprivileged user
# (entrypoint.sh); only tailscaled runs as root, so its node key and control socket stay out
# of the bots' reach.
COPY --from=tailscale /usr/local/bin/tailscaled /usr/local/bin/tailscaled
COPY --from=tailscale /usr/local/bin/tailscale /usr/local/bin/tailscale
COPY --from=litestream /usr/local/bin/litestream /usr/local/bin/litestream
COPY --chmod=0755 deploy/railway/entrypoint.sh /usr/local/bin/entrypoint.sh
COPY --from=builder --chmod=0755 /out/rushdino /usr/local/bin/rushdino

# HOME on the volume keeps the bots' CLI sign-ins (codex, claude), git config and SSH keys
# across deploys. The server copies data.db aside before a new version migrates it. A stop
# (Railway deploying a new image) waits up to 100 s for running turns; the host's own grace
# (RAILWAY_DEPLOYMENT_DRAINING_SECONDS, compose stop_grace_period) is a little longer.
ENV RUSHDINO_HOME=/data/rushdino \
    HOME=/data/home \
    RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1 \
    RUSHDINO_SHUTDOWN_DRAIN_SECS=100 \
    TAILSCALE_STATE_DIR=/data/tailscale \
    RUSHDINO_HOST=127.0.0.1 \
    RUSHDINO_PORT=28847

# The remote port desktops connect to (HTTPS with the server's own certificate). Behind
# Railway's edge the server listens on $PORT instead.
EXPOSE 28843

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
