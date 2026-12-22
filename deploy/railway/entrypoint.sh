#!/usr/bin/env bash
set -euo pipefail

export RUSHDINO_HOME="${RUSHDINO_HOME:-/data/rushdino}"
RUSHDINO_PORT="${RUSHDINO_PORT:-28847}"
export RUSHDINO_SERVER_NAME="${RUSHDINO_SERVER_NAME:-rushdino}"

case "${TAILSCALE_ENABLED:-false}" in
  ""|false|0) ;;
  *)
    echo "TAILSCALE_ENABLED is no longer supported in the RushDino container image; unset it and connect over HTTPS via the remote port." >&2
    exit 1
    ;;
esac

# The server and every bot command run as this unprivileged user. Root is used only on first
# boot when a mounted volume (e.g. Railway) is still owned by root, before dropping all
# privileges with --no-new-privs. When already running as non-root (e.g. K8s runAsNonRoot),
# chown and setpriv are skipped.
SERVER_USER="rushdino"
AS_SERVER_USER=()
mkdir -p "${RUSHDINO_HOME}" "${HOME}"
if [ "$(id -u)" -eq 0 ] && id "${SERVER_USER}" >/dev/null 2>&1; then
  AS_SERVER_USER=(setpriv --reuid="${SERVER_USER}" --regid="${SERVER_USER}" --init-groups
    --inh-caps=-all --bounding-set=-all --no-new-privs --)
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

connect_hint() {
  if [ -n "${RAILWAY_SERVICE_ID+x}" ]; then
    echo "Connect RushDino Desktop: run railway ssh -- rushdino connect-code, then paste it in Add server."
    if [ "${RUSHDINO_REMOTE__MODE}" != "off" ]; then
      echo "If needed, add --url https://<your-generated-domain>.up.railway.app to the command."
    fi
  elif [ -n "${RUSHDINO_SETUP_CODE:-}" ]; then
    echo "Connect RushDino Desktop: paste the RUSHDINO_SETUP_CODE value and enter the server address (it works once; later ones: rushdino connect-code)."
  else
    echo "Connect RushDino Desktop with a one-time code: docker exec <container> rushdino connect-code"
  fi
}

remote_hint() {
  case "${RUSHDINO_REMOTE__MODE}" in
    off)
      echo "The remote port is off; the API listens on http://${RUSHDINO_HOST:-127.0.0.1}:${RUSHDINO_PORT} inside the container only"
      ;;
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
    connect_hint
  fi
}

# Idempotent home & api_secret bootstrap (never prints credentials).
"${AS_SERVER_USER[@]}" /usr/local/bin/rushdino init >/dev/null
remote_hint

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
