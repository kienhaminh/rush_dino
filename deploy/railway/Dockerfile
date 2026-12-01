FROM docker.io/tailscale/tailscale:stable AS tailscale
FROM docker.io/litestream/litestream:0.3 AS litestream

FROM rust:1-bookworm AS builder
WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY spaces ./spaces

# Railway builders have tighter memory limits than release runners; thin LTO avoids OOM.
RUN CARGO_PROFILE_RELEASE_LTO=thin \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=4 \
    cargo build --locked --release -p rushdino-cli

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        git \
        ripgrep \
        tini \
    && rm -rf /var/lib/apt/lists/*

COPY --from=tailscale /usr/local/bin/tailscaled /usr/local/bin/tailscaled
COPY --from=tailscale /usr/local/bin/tailscale /usr/local/bin/tailscale
COPY --from=litestream /usr/local/bin/litestream /usr/local/bin/litestream
COPY --from=builder /src/target/release/rushdino /usr/local/bin/rushdino
COPY deploy/railway/entrypoint.sh /usr/local/bin/entrypoint.sh

RUN chmod +x /usr/local/bin/entrypoint.sh

ENV RUSHDINO_HOME=/data/rushdino \
    TAILSCALE_STATE_DIR=/data/tailscale \
    RUSHDINO_HOST=127.0.0.1 \
    RUSHDINO_PORT=28847 \
    RUSHDINO_WEB__ENABLED=false

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
