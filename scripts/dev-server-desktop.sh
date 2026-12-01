#!/usr/bin/env bash
# Dual cargo-watch live dev runner for RushDino Server + GPUI Desktop (`crates/desktop`).
#
#   scripts/dev-server-desktop.sh [--reset] [--desktop-only] [--once] [cargo-run-args...]
#
# Runs independent `cargo-watch` loops (root `target/` for backend crates + `spaces/`,
# and `crates/desktop/target/` for the GPUI UI + `web/public/providers/`) with fixed
# API/Web ports + HMAC secret and persistent UI state across reloads.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RESET_STATE=0
DESKTOP_ONLY=0
RUN_ONCE=0
PAIR_MODE=0
EXTRA_ARGS=()

for arg in "$@"; do
  case "$arg" in
    -h|--help)
      cat <<'EOF'
Usage: scripts/dev-server-desktop.sh [OPTIONS] [cargo-run-args...]

Runs RushDino Server + GPUI Desktop in dev mode with dual cargo-watch hot-reload.

Options:
  --reset         Clear saved dev UI state ($RUSHDINO_DESKTOP_DEV_STATE) before launch
  --desktop-only  Run the server statically without watching backend crates
  --once          Run Desktop once without cargo-watch (static server)
  --pair          Launch Desktop unconfigured so you can test the pairing UI locally
  -h, --help      Show this help

Environment:
  RUSHDINO_URL                 Connect to an existing server instead of starting one
  RUSHDINO_DEV_SERVER_LOGS=1   Stream backend build and server logs to stdout
  RUSHDINO_DESKTOP_DEV_STATE   Override saved UI session JSON path
EOF
      exit 0
      ;;
    --reset)
      RESET_STATE=1
      ;;
    --desktop-only)
      DESKTOP_ONLY=1
      ;;
    --once)
      RUN_ONCE=1
      DESKTOP_ONLY=1
      ;;
    --pair)
      PAIR_MODE=1
      ;;
    *)
      EXTRA_ARGS+=("$arg")
      ;;
  esac
done

if [[ "$RUN_ONCE" != "1" ]] && ! command -v cargo-watch >/dev/null 2>&1; then
  echo "error: cargo-watch is required. Install with: cargo install cargo-watch" >&2
  exit 1
fi

if [[ -z "${RUSTC_WRAPPER+set}" ]] && ! command -v sccache >/dev/null 2>&1; then
  export RUSTC_WRAPPER=""
fi

export RUSHDINO_DESKTOP_DEV_STATE="${RUSHDINO_DESKTOP_DEV_STATE:-${TMPDIR:-/tmp}/rushdino-desktop-dev-state.json}"
if [[ "$RESET_STATE" == "1" ]]; then
  rm -f "$RUSHDINO_DESKTOP_DEV_STATE"
fi

PAIR_HOME="${TMPDIR:-/tmp}/rushdino-pair-dev-home"
if [[ "$PAIR_MODE" == "1" ]]; then
  export RUSHDINO_DESKTOP_SERVERS_PATH="${RUSHDINO_DESKTOP_SERVERS_PATH:-${TMPDIR:-/tmp}/rushdino-pair-dev-servers.json}"
  if [[ "$RESET_STATE" == "1" ]]; then
    rm -rf "$PAIR_HOME" "$RUSHDINO_DESKTOP_SERVERS_PATH"
  fi
fi

SERVER_PID=""
TAIL_PID=""
SERVER_LOG="${TMPDIR:-/tmp}/rushdino-dev-server-desktop.log"

cleanup() {
  if [[ -n "$TAIL_PID" ]] && kill -0 "$TAIL_PID" >/dev/null 2>&1; then
    kill -TERM "$TAIL_PID" >/dev/null 2>&1 || true
  fi
  if [[ -n "$SERVER_PID" ]]; then
    if command -v pkill >/dev/null 2>&1; then
      pkill -TERM -P "$SERVER_PID" >/dev/null 2>&1 || true
    fi
    if kill -0 "$SERVER_PID" >/dev/null 2>&1; then
      kill -TERM "$SERVER_PID" >/dev/null 2>&1 || true
      for _ in $(seq 1 20); do
        if ! kill -0 "$SERVER_PID" >/dev/null 2>&1; then
          break
        fi
        sleep 0.1
      done
      kill -KILL "$SERVER_PID" >/dev/null 2>&1 || true
    fi
    wait "$SERVER_PID" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT INT TERM

if [[ -z "${RUSHDINO_URL:-}" ]]; then
  read -r API_PORT WEB_PORT < <(
    python3 -c '
import socket
s1 = socket.socket(); s1.bind(("127.0.0.1", 0))
s2 = socket.socket(); s2.bind(("127.0.0.1", 0))
print(s1.getsockname()[1], s2.getsockname()[1])
s1.close(); s2.close()
'
  )

  if command -v openssl >/dev/null 2>&1; then
    SECRET="$(openssl rand -hex 32)"
  else
    SECRET="$(python3 -c 'import secrets; print(secrets.token_hex(32))')"
  fi

  export RUSHDINO_URL="http://127.0.0.1:${API_PORT}"
  export RUSHDINO_WEB_URL="http://127.0.0.1:${WEB_PORT}"
  export RUSH_DINO_API_SECRET="$SECRET"

  SERVER_BIN="${RUSHDINO_SERVER_BIN:-$ROOT/target/debug/rushdino}"
  : >"$SERVER_LOG"

  if [[ "$DESKTOP_ONLY" == "1" ]]; then
    if [[ ! -x "$SERVER_BIN" ]]; then
      echo "[dev-server-desktop] Building rushdino-cli…"
      (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
    fi
    if [[ "$PAIR_MODE" == "1" ]]; then
      RUSHDINO_HOME="$PAIR_HOME" "$SERVER_BIN" init --no-web >/dev/null
    fi
    echo "[dev-server-desktop] Starting server on ${RUSHDINO_URL}…"
    (
      cd "$HOME"
      if [[ "$PAIR_MODE" == "1" ]]; then
        export RUSHDINO_HOME="$PAIR_HOME"
      fi
      RUSHDINO_HOST=127.0.0.1 \
      RUSHDINO_PORT="$API_PORT" \
      RUSHDINO_WEB__HOST=127.0.0.1 \
      RUSHDINO_WEB__PORT="$WEB_PORT" \
      RUSH_DINO_API_SECRET="$SECRET" \
      RUST_LOG="${RUST_LOG:-info}" \
        exec "$SERVER_BIN" start --foreground
    ) >"$SERVER_LOG" 2>&1 </dev/null &
    SERVER_PID="$!"
  else
    echo "[dev-server-desktop] Ensuring rushdino-cli is built…"
    (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
    if [[ "$PAIR_MODE" == "1" ]]; then
      RUSHDINO_HOME="$PAIR_HOME" "$ROOT/target/debug/rushdino" init --no-web >/dev/null
    fi
    echo "[dev-server-desktop] Starting watched server on ${RUSHDINO_URL}…"
    SERVER_CMD="cargo build -p rushdino-cli --bin rushdino && cd \"$HOME\" && exec \"$ROOT/target/debug/rushdino\" start --foreground"
    (
      cd "$ROOT"
      if [[ "$PAIR_MODE" == "1" ]]; then
        export RUSHDINO_HOME="$PAIR_HOME"
      fi
      RUSHDINO_HOST=127.0.0.1 \
      RUSHDINO_PORT="$API_PORT" \
      RUSHDINO_WEB__HOST=127.0.0.1 \
      RUSHDINO_WEB__PORT="$WEB_PORT" \
      RUSH_DINO_API_SECRET="$SECRET" \
      RUST_LOG="${RUST_LOG:-info}" \
        exec cargo watch \
          -d 0.3 \
          --why \
          -w crates/agent \
          -w crates/auth \
          -w crates/cli \
          -w crates/common \
          -w crates/providers \
          -w crates/security \
          -w crates/server \
          -w crates/space \
          -w spaces \
          -w Cargo.toml \
          -s "$SERVER_CMD"
    ) >"$SERVER_LOG" 2>&1 </dev/null &
    SERVER_PID="$!"
  fi

  if [[ "${RUSHDINO_DEV_SERVER_LOGS:-0}" == "1" ]]; then
    tail -n 0 -F "$SERVER_LOG" &
    TAIL_PID="$!"
  fi

  HEALTHY=0
  for _ in $(seq 1 200); do
    if curl -fsS "${RUSHDINO_URL}/healthz" >/dev/null 2>&1; then
      HEALTHY=1
      break
    fi
    if ! kill -0 "$SERVER_PID" >/dev/null 2>&1; then
      echo "[dev-server-desktop] Backend exited unexpectedly. Recent log:" >&2
      tail -n 40 "$SERVER_LOG" >&2 || true
      exit 1
    fi
    if grep -qE '^\[Finished running\. Exit status: [1-9]' "$SERVER_LOG" 2>/dev/null; then
      echo "[dev-server-desktop] Backend build/start failed. Recent log:" >&2
      tail -n 40 "$SERVER_LOG" >&2 || true
      exit 1
    fi
    sleep 0.1
  done

  if [[ "$HEALTHY" != "1" ]]; then
    echo "[dev-server-desktop] Timed out waiting for ${RUSHDINO_URL}/healthz. Recent log:" >&2
    tail -n 40 "$SERVER_LOG" >&2 || true
    exit 1
  fi
fi

if [[ "$PAIR_MODE" == "1" ]]; then
  PAIR_TARGET_URL="$RUSHDINO_URL"
  unset RUSHDINO_URL RUSHDINO_WEB_URL RUSH_DINO_API_SECRET
  echo "[dev-server-desktop] Pair mode: enter $PAIR_TARGET_URL in RushDino Desktop"
  echo "[dev-server-desktop] Approve:   RUSHDINO_HOME=\"$PAIR_HOME\" \"$ROOT/target/debug/rushdino\" pair approve <CODE>"
  echo "[dev-server-desktop] Servers:   $RUSHDINO_DESKTOP_SERVERS_PATH"
else
  echo "[dev-server-desktop] API:       $RUSHDINO_URL"
  echo "[dev-server-desktop] Web:       ${RUSHDINO_WEB_URL:-$RUSHDINO_URL}"
fi
echo "[dev-server-desktop] Server log:$SERVER_LOG"
echo "[dev-server-desktop] Dev state: $RUSHDINO_DESKTOP_DEV_STATE"
if [[ "$DESKTOP_ONLY" == "1" ]]; then
  echo "[dev-server-desktop] Server:    static"
else
  echo "[dev-server-desktop] Server watch: crates/{agent,auth,cli,common,providers,security,server,space}, spaces/, Cargo.toml"
fi

cd "$ROOT/crates/desktop"
if [[ "$RUN_ONCE" == "1" ]]; then
  echo "[dev-server-desktop] Desktop:   single run (--once)"
  if [[ "${#EXTRA_ARGS[@]}" -gt 0 ]]; then
    cargo run "${EXTRA_ARGS[@]}"
  else
    cargo run
  fi
  exit 0
fi

echo "[dev-server-desktop] Desktop watch: crates/desktop/{src,assets,Cargo.toml}, web/public/providers"
RUN_CMD="run"
if [[ "${#EXTRA_ARGS[@]}" -gt 0 ]]; then
  RUN_CMD="run ${EXTRA_ARGS[*]}"
fi

cargo watch \
  -d 0.25 \
  -c \
  --why \
  -w src \
  -w assets \
  -w ../../web/public/providers \
  -w Cargo.toml \
  -x "$RUN_CMD"
