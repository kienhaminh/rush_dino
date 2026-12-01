#!/usr/bin/env bash
set -euo pipefail

export RUSHDINO_HOME="${RUSHDINO_HOME:-/data/rushdino}"
TAILSCALE_ENABLED="${TAILSCALE_ENABLED:-true}"
TAILSCALE_STATE_DIR="${TAILSCALE_STATE_DIR:-/data/tailscale}"
TAILSCALE_SOCKET="/var/run/tailscale/tailscaled.sock"
RUSHDINO_PORT="${RUSHDINO_PORT:-28847}"
TS_HOSTNAME="${TS_HOSTNAME:-rushdino}"
export RUSHDINO_SERVER_NAME="${RUSHDINO_SERVER_NAME:-${TS_HOSTNAME}}"

mkdir -p "${RUSHDINO_HOME}"

# Idempotent home & api_secret bootstrap (never prints credentials).
/usr/local/bin/rushdino init --no-web >/dev/null

TAILSCALED_PID=""
cleanup() {
  if [ -n "${TAILSCALED_PID}" ] && kill -0 "${TAILSCALED_PID}" 2>/dev/null; then
    kill -TERM "${TAILSCALED_PID}" 2>/dev/null || true
    wait "${TAILSCALED_PID}" 2>/dev/null || true
  fi
}

case "${TAILSCALE_ENABLED}" in
  true|1)
    mkdir -p "${TAILSCALE_STATE_DIR}" /var/run/tailscale
    trap cleanup EXIT INT TERM

    /usr/local/bin/tailscaled \
      --state="${TAILSCALE_STATE_DIR}/tailscaled.state" \
      --socket="${TAILSCALE_SOCKET}" \
      --tun=userspace-networking \
      >/tmp/tailscaled.log 2>&1 &
    TAILSCALED_PID=$!

    for _ in $(seq 1 60); do
      if [ -S "${TAILSCALE_SOCKET}" ]; then
        break
      fi
      if ! kill -0 "${TAILSCALED_PID}" 2>/dev/null; then
        echo "tailscaled exited unexpectedly:" >&2
        tail -n 40 /tmp/tailscaled.log >&2 || true
        exit 1
      fi
      sleep 0.25
    done

    if [ ! -S "${TAILSCALE_SOCKET}" ]; then
      echo "timed out waiting for tailscaled socket at ${TAILSCALE_SOCKET}" >&2
      exit 1
    fi

    if [ -s "${TAILSCALE_STATE_DIR}/tailscaled.state" ]; then
      if ! /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" up \
        --hostname="${TS_HOSTNAME}" \
        --accept-dns=false; then
        if [ -n "${TS_AUTHKEY:-}" ]; then
          /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" up \
            --authkey="${TS_AUTHKEY}" \
            --hostname="${TS_HOSTNAME}" \
            --accept-dns=false
        else
          exit 1
        fi
      fi
    elif [ -n "${TS_AUTHKEY:-}" ]; then
      /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" up \
        --authkey="${TS_AUTHKEY}" \
        --hostname="${TS_HOSTNAME}" \
        --accept-dns=false
    else
      echo "TS_AUTHKEY is required on first boot when ${TAILSCALE_STATE_DIR}/tailscaled.state is absent." >&2
      exit 1
    fi

    # Publish only the HMAC-authenticated API listener over Tailscale Serve on HTTPS 443.
    /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" serve --bg --https=443 "http://127.0.0.1:${RUSHDINO_PORT}"

    TS_DNS_NAME="$(
      /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" status --json 2>/dev/null \
        | sed -n 's/.*"DNSName"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
        | head -n 1 \
        | sed 's/\.$//'
    )"
    if [ -n "${TS_DNS_NAME}" ]; then
      echo "RushDino private API ready at https://${TS_DNS_NAME}"
    else
      echo "RushDino private API ready on Tailscale host '${TS_HOSTNAME}'"
    fi
    echo "Pair from RushDino Desktop, then approve via: railway ssh -- rushdino pair approve <CODE>"
    ;;
  false|0)
    echo "Tailscale disabled (TAILSCALE_ENABLED=${TAILSCALE_ENABLED}); listening on http://${RUSHDINO_HOST:-127.0.0.1}:${RUSHDINO_PORT}"
    echo "Approve desktop pairing via: docker exec <container> rushdino pair approve <CODE>"
    ;;
  *)
    echo "invalid TAILSCALE_ENABLED='${TAILSCALE_ENABLED}'; expected true, false, 1, or 0" >&2
    exit 1
    ;;
esac

if [ -n "${LITESTREAM_REPLICA_URL:-}" ]; then
  /usr/local/bin/litestream restore \
    -if-db-not-exists \
    -if-replica-exists \
    -o "${RUSHDINO_HOME}/data.db" \
    "${LITESTREAM_REPLICA_URL}"
  exec /usr/local/bin/litestream replicate \
    -exec "/usr/local/bin/rushdino start --foreground" \
    "${RUSHDINO_HOME}/data.db" \
    "${LITESTREAM_REPLICA_URL}"
fi

exec /usr/local/bin/rushdino start --foreground
