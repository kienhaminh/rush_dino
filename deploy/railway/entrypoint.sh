#!/usr/bin/env bash
set -euo pipefail

export RUSHDINO_HOME="${RUSHDINO_HOME:-/data/rushdino}"
# Desktops reach the server at its own address (the remote port); Tailscale is optional.
TAILSCALE_ENABLED="${TAILSCALE_ENABLED:-false}"
TAILSCALE_STATE_DIR="${TAILSCALE_STATE_DIR:-/data/tailscale}"
TAILSCALE_SOCKET="/var/run/tailscale/tailscaled.sock"
RUSHDINO_PORT="${RUSHDINO_PORT:-28847}"
TS_HOSTNAME="${TS_HOSTNAME:-rushdino}"
export RUSHDINO_SERVER_NAME="${RUSHDINO_SERVER_NAME:-${TS_HOSTNAME}}"

# The server and every bot command run as this unprivileged user; this script stays root only
# to run tailscaled. A volume from an image that ran everything as root is handed over once.
SERVER_USER="rushdino"
AS_SERVER_USER=()
mkdir -p "${RUSHDINO_HOME}" "${HOME}"
if id "${SERVER_USER}" >/dev/null 2>&1; then
  AS_SERVER_USER=(setpriv --reuid="${SERVER_USER}" --regid="${SERVER_USER}" --init-groups
    --inh-caps=-all --bounding-set=-all --)
  for dir in "${RUSHDINO_HOME}" "${HOME}"; do
    if [ "$(stat -c %U "${dir}")" != "${SERVER_USER}" ]; then
      chown -R "${SERVER_USER}:${SERVER_USER}" "${dir}"
    fi
  done
fi

# The remote port, unless RUSHDINO_REMOTE__MODE says otherwise (`off` turns it off): on
# Railway plain HTTP on $PORT, which Railway's edge serves as HTTPS once the service has a
# public domain (before one, nothing outside the project reaches it, and the port is already
# there for Railway to target when the domain is made); elsewhere HTTPS on 28843 with a
# certificate the server makes and connect codes pin.
if [ -z "${RUSHDINO_REMOTE__MODE:-}" ]; then
  if [ -n "${RAILWAY_PUBLIC_DOMAIN:-}" ] || [ -n "${RAILWAY_SERVICE_ID:-}" ]; then
    export RUSHDINO_REMOTE__MODE=edge
  else
    export RUSHDINO_REMOTE__MODE=tls
  fi
fi
if [ "${RUSHDINO_REMOTE__MODE}" = "edge" ] && [ -z "${RUSHDINO_REMOTE__PORT:-}" ] && [ -n "${PORT:-}" ]; then
  export RUSHDINO_REMOTE__PORT="${PORT}"
fi
REMOTE_PORT="${RUSHDINO_REMOTE__PORT:-28843}"

remote_hint() {
  case "${RUSHDINO_REMOTE__MODE}" in
    edge)
      if [ -n "${RUSHDINO_REMOTE__PUBLIC_URL:-}" ]; then
        echo "RushDino ready for desktops at ${RUSHDINO_REMOTE__PUBLIC_URL}"
      elif [ -n "${RAILWAY_PUBLIC_DOMAIN:-}" ]; then
        echo "RushDino ready for desktops at https://${RAILWAY_PUBLIC_DOMAIN}"
      elif [ -n "${RAILWAY_SERVICE_ID:-}" ]; then
        echo "No public domain yet: generate one under Settings › Networking (target port ${REMOTE_PORT}); desktops then connect to it"
      else
        echo "Remote port: plain HTTP on ${REMOTE_PORT} for the proxy in front; set RUSHDINO_REMOTE__PUBLIC_URL to the address desktops use"
      fi
      ;;
    tls)
      echo "Remote port: HTTPS on ${REMOTE_PORT} with the server's own certificate, pinned by connect codes${RUSHDINO_REMOTE__PUBLIC_URL:+ (desktops use ${RUSHDINO_REMOTE__PUBLIC_URL})}"
      if [ -z "${RUSHDINO_REMOTE__PUBLIC_URL:-}" ]; then
        # Inside a container the server only knows the container's own address.
        echo "Set RUSHDINO_REMOTE__PUBLIC_URL=https://<address desktops reach>:${REMOTE_PORT} (compose: RUSHDINO_PUBLIC_URL), or pass that address to rushdino connect-code --url"
      fi
      ;;
  esac
  if [ "${RUSHDINO_REMOTE__MODE}" != "off" ]; then
    if [ -n "${RUSHDINO_SETUP_CODE:-}" ]; then
      echo "Connect RushDino Desktop: paste the RUSHDINO_SETUP_CODE value from your service's Variables as the connect code with the address above (it works once; later ones: rushdino connect-code)."
    else
      echo "Connect RushDino Desktop with a one-time code: railway ssh -- rushdino connect-code (or docker exec <container> rushdino connect-code)"
    fi
  fi
}

# Idempotent home & api_secret bootstrap (never prints credentials).
"${AS_SERVER_USER[@]}" /usr/local/bin/rushdino init >/dev/null

ts_backend_state() {
  /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" status --json 2>/dev/null \
    | sed -n 's/.*"BackendState"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    | head -n 1
}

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
    # The node key stays root's: no bot command can read it or join another tailnet with it.
    chown root:root "${TAILSCALE_STATE_DIR}"
    chmod 700 "${TAILSCALE_STATE_DIR}"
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

    # tailscaled writes its state file as soon as it starts, before any login, so whether the
    # node still has to log in comes from its backend state, not from that file.
    TS_BACKEND_STATE=""
    for _ in $(seq 1 60); do
      TS_BACKEND_STATE="$(ts_backend_state)"
      case "${TS_BACKEND_STATE}" in
        ""|NoState) sleep 0.25 ;;
        *) break ;;
      esac
    done

    if [ "${TS_BACKEND_STATE}" = "NeedsLogin" ]; then
      if [ -z "${TS_AUTHKEY:-}" ]; then
        echo "This node is not logged in to a tailnet: set TS_AUTHKEY (a Tailscale auth key) and redeploy." >&2
        exit 1
      fi
      /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" up \
        --authkey="${TS_AUTHKEY}" \
        --hostname="${TS_HOSTNAME}" \
        --accept-dns=false \
        --timeout=120s
    else
      # Logged in on an earlier boot (state on the volume): the auth key is not needed again.
      /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" up \
        --hostname="${TS_HOSTNAME}" \
        --accept-dns=false \
        --timeout=120s
    fi

    # On a boot with saved state, `up` returns before the node has reached the coordination
    # server, and Serve then fails with "zero serverNoiseKey". Wait until the node runs; on
    # Railway (2026-12-09) the state already read Running while that first Serve call still
    # failed, so the call below is retried as well.
    for _ in $(seq 1 240); do
      [ "$(ts_backend_state)" = "Running" ] && break
      sleep 0.5
    done

    # Publish only the HMAC-authenticated API listener over Tailscale Serve on HTTPS 443.
    # A tailnet where Serve is not enabled yet makes this call wait until the owner enables it.
    TS_SERVE_OK=false
    for attempt in 1 2 3 4 5 6; do
      if /usr/local/bin/tailscale --socket="${TAILSCALE_SOCKET}" serve --bg --https=443 "http://127.0.0.1:${RUSHDINO_PORT}"; then
        TS_SERVE_OK=true
        break
      fi
      echo "tailscale serve failed (attempt ${attempt} of 6); retrying in 5s" >&2
      sleep 5
    done
    if [ "${TS_SERVE_OK}" != "true" ]; then
      echo "Tailscale Serve could not be set up; tailscaled log:" >&2
      tail -n 40 /tmp/tailscaled.log >&2 || true
      exit 1
    fi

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
    if [ "${RUSHDINO_REMOTE__MODE}" = "off" ]; then
      if [ -n "${RUSHDINO_SETUP_CODE:-}" ]; then
        echo "Connect RushDino Desktop: paste the RUSHDINO_SETUP_CODE value from your service's Variables as the connect code and enter this address (the code works once; later ones: rushdino connect-code)."
      else
        echo "Connect RushDino Desktop with a one-time code: railway ssh -- rushdino connect-code (or docker exec <container> rushdino connect-code)"
      fi
    fi
    remote_hint
    ;;
  false|0)
    if [ "${RUSHDINO_REMOTE__MODE}" = "off" ]; then
      echo "Tailscale and the remote port are off; the API listens on http://${RUSHDINO_HOST:-127.0.0.1}:${RUSHDINO_PORT} inside the container only"
    fi
    remote_hint
    ;;
  *)
    echo "invalid TAILSCALE_ENABLED='${TAILSCALE_ENABLED}'; expected true, false, 1, or 0" >&2
    exit 1
    ;;
esac

if [ -n "${LITESTREAM_REPLICA_URL:-}" ]; then
  "${AS_SERVER_USER[@]}" /usr/local/bin/litestream restore \
    -if-db-not-exists \
    -if-replica-exists \
    -o "${RUSHDINO_HOME}/data.db" \
    "${LITESTREAM_REPLICA_URL}"
  exec "${AS_SERVER_USER[@]}" /usr/local/bin/litestream replicate \
    -exec "/usr/local/bin/rushdino start --foreground" \
    "${RUSHDINO_HOME}/data.db" \
    "${LITESTREAM_REPLICA_URL}"
fi

exec "${AS_SERVER_USER[@]}" /usr/local/bin/rushdino start --foreground
