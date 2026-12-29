# syntax=docker/dockerfile:1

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

# Daily backups must parse the same schema as the server. Ordered JSON
# aggregates in task_state require SQLite 3.44 or newer.
FROM debian:trixie-slim AS base

# ffmpeg (video frames, audio for transcription) and poppler-utils (PDF text and page images)
# let the server read attachments a model cannot take natively.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        ffmpeg \
        git \
        gzip \
        poppler-utils \
        ripgrep \
        sqlite3 \
        tini \
        util-linux \
    && sqlite3 -bail :memory: 'SELECT json_group_array(x ORDER BY x) FROM (SELECT 1 AS x);' \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --user-group --home-dir /data/home --no-create-home \
        --shell /bin/bash rushdino

# Opt-in Linux amd64 tools. A local build can bundle them, or a service on
# the standard release can install them on ephemeral storage at startup.
COPY --chmod=0755 <<'INSTALL' /usr/local/bin/install-clis
#!/bin/bash
set -euo pipefail
[[ $(uname -m) == x86_64 ]] || { echo "Bundled CLIs require linux/amd64" >&2; exit 1; }
work=$(mktemp -d)
test_home=$(mktemp -d /var/lib/cli-test.XXXXXXXX)
trap 'rm -rf -- "$work" "$test_home"' EXIT
cd "$work"

fetch() {
  curl -q --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 20 \
    --max-time 600 -o "$1" "$2"
  printf '%s  %s\n' "$3" "$1" | sha256sum --check -
}

# Keep Codex's complete package including the exec and code-mode helpers.
fetch codex.tgz \
  https://releases.openai.com/codex/releases/0.177.4/codex-package-x86_64-unknown-linux-musl.tar.gz \
  5723c51c71532ed4b14f842a1378b1662ec893164613f639aa61a6bdb13248e9
install -d /opt/codex
tar --no-same-owner -xzf codex.tgz -C /opt/codex
ln -sfn /opt/codex/bin/codex /usr/local/bin/codex

fetch claude \
  https://downloads.claude.ai/claude-code-releases/2.1.346/linux-x64/claude \
  b76dfbed1b73751a5485bb8d44ea15325854909ac82010a77143b6210c220d06
install -m 0755 claude /usr/local/bin/claude

fetch agy.tgz \
  https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.3-6436761342181376/linux-x64/cli_linux_x64.tar.gz \
  1896de6a1430d1d3d2441dacba76750fa1c525186acb7bdba4fd1a17d727417d
tar -xOzf agy.tgz antigravity > agy
install -m 0755 agy /usr/local/bin/agy

fetch opencode.tgz \
  https://registry.npmjs.org/opencode-linux-x64/-/opencode-linux-x64-1.19.6.tgz \
  378f7ba827c63e61390e35b9b26336c56b202bfe71a531cd10b488da771321ff
tar -xOzf opencode.tgz package/bin/opencode > opencode
install -m 0755 opencode /usr/local/bin/opencode

# Verify the executables as the server user with a disposable home.
chown rushdino:rushdino "$test_home"
setpriv --reuid=rushdino --regid=rushdino --init-groups --no-new-privs -- \
  env -i PATH=/usr/local/bin:/usr/bin:/bin HOME="$test_home" DISABLE_AUTOUPDATER=1 \
    AGY_CLI_DISABLE_AUTO_UPDATE=true OPENCODE_DISABLE_AUTOUPDATE=true sh -e <<'CHECK'
cd "$HOME"
for app in codex claude agy opencode; do timeout 30 "$app" --version; done
CHECK
touch /opt/codex/.clis-ready
INSTALL
ARG RUSHDINO_BUNDLE_CLIS=0
RUN if [ "$RUSHDINO_BUNDLE_CLIS" = 1 ]; then /usr/local/bin/install-clis; fi

# The entrypoint runs the server, bot commands and backups as rushdino.
COPY --from=litestream /usr/local/bin/litestream /usr/local/bin/litestream
COPY --chmod=0755 deploy/railway/entrypoint.sh /usr/local/bin/entrypoint.sh

# HOME on the volume keeps the bots' CLI sign-ins (codex, claude), git config and SSH keys
# across deploys. The server copies data.db aside before a new version migrates it. A stop
# (Railway deploying a new image) waits up to 100 s for running turns; the host's own grace
# (RAILWAY_DEPLOYMENT_DRAINING_SECONDS, compose stop_grace_period) is a little longer.
ENV RUSHDINO_HOME=/data/rushdino \
    HOME=/data/home \
    RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1 \
    RUSHDINO_SHUTDOWN_DRAIN_SECS=100 \
    RUSHDINO_HOST=127.0.0.1 \
    RUSHDINO_PORT=28847

# The remote port desktops connect to (HTTPS with the server's own certificate). Behind
# Railway's edge the server listens on $PORT instead.
EXPOSE 28843

ENTRYPOINT ["/usr/bin/tini", "-g", "--", "/usr/local/bin/entrypoint.sh"]

# Releases and PR builds supply a verified binary for each architecture.
FROM base AS prebuilt
ARG TARGETARCH
COPY --chmod=0755 prebuilt/rushdino-${TARGETARCH} /usr/local/bin/rushdino

# Default for builds from a repository checkout.
FROM base AS runtime
COPY --from=builder --chmod=0755 /out/rushdino /usr/local/bin/rushdino
