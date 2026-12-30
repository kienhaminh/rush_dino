#!/usr/bin/env bash
# Live cargo-watch dev runner for RushDino Server and GPUI Desktop (`crates/desktop`).
#
#   scripts/run.sh [--server | --desktop] [--reset] [--desktop-only] [--once] [--pair] [cargo-run-args...]
#
# Runs independent `cargo-watch` loops (root `target/` for backend crates,
# and `crates/desktop/target/` for the GPUI UI and its assets) with fixed
# API port + HMAC secret and persistent UI state across reloads.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# Cargo invokes this runner only after a successful Desktop build, with
# the resolved executable and original app arguments. Release the cleanup
# lease before starting the long-lived app.
if [[ "${1:-}" == --launch-built-desktop ]]; then
  shift
  RUSHDINO_PRUNE_WORKSPACE=desktop "$ROOT/scripts/prune-target.sh" auto || true
  exec "$@"
fi

MODE="both"
SET_SERVER=0
SET_DESKTOP=0
RESET_STATE=0
DESKTOP_ONLY=0
RUN_ONCE=0
PAIR_MODE=0
EXTRA_ARGS=()

for arg in "$@"; do
  case "$arg" in
    -h|--help)
      cat <<'EOF'
Usage: scripts/run.sh [OPTIONS] [cargo-run-args...]

Runs RushDino Server and/or GPUI Desktop in dev mode with cargo-watch hot-reload.

Modes (default runs both together):
  --server        Run only the backend server (writes connection info to $RUSHDINO_DEV_ENV)
  --desktop       Run only the GPUI desktop app (connects to running --server or $RUSHDINO_URL)

Options:
  --reset         Clear saved dev UI state ($RUSHDINO_DESKTOP_DEV_STATE) before launch;
                  in --server mode, also regenerate RUSH_DINO_API_SECRET
  --desktop-only  Combined mode only: run server statically without watching backend crates
  --once          Run without cargo-watch (in combined mode, also runs server statically)
  --pair          Launch in local pairing mode with an isolated home
  -h, --help      Show this help

Environment:
  RUSHDINO_PORT                Server port for --server (default: 28848) or combined mode
  RUSHDINO_URL                 Connect to an existing server instead of starting/reading one
  RUSH_DINO_API_SECRET         Override HMAC secret for server/desktop auth
  RUSHDINO_DEV_ENV             Shared env file path (default: $TMPDIR/rushdino-dev-server.env)
  RUSHDINO_DEV_SERVER_LOGS=1   Combined mode: stream backend build and server logs to stdout
  RUSHDINO_DESKTOP_DEV_STATE   Override saved UI session JSON path
EOF
      exit 0
      ;;
    --server)
      SET_SERVER=1
      MODE="server"
      ;;
    --desktop)
      SET_DESKTOP=1
      MODE="desktop"
      ;;
    --reset)
      RESET_STATE=1
      ;;
    --desktop-only)
      DESKTOP_ONLY=1
      ;;
    --once)
      RUN_ONCE=1
      ;;
    --pair)
      PAIR_MODE=1
      ;;
    *)
      EXTRA_ARGS+=("$arg")
      ;;
  esac
done

if [[ "$SET_SERVER" == "1" && "$SET_DESKTOP" == "1" ]]; then
  echo "[run] Error: --server and --desktop cannot be combined. Omit both to run together." >&2
  exit 2
fi

if [[ "$DESKTOP_ONLY" == "1" && "$MODE" != "both" ]]; then
  echo "[run] Error: --desktop-only can only be used in combined mode (without --server or --desktop)." >&2
  exit 2
fi

if [[ "$MODE" == "both" && "$RUN_ONCE" == "1" ]]; then
  DESKTOP_ONLY=1
fi

if [[ "$RUN_ONCE" != "1" ]] && ! command -v cargo-watch >/dev/null 2>&1; then
  echo "error: cargo-watch is required. Install with: cargo install cargo-watch" >&2
  exit 1
fi

# Best effort, throttled per target. Never restart an existing shared daemon.
export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-8G}"
export RUSHDINO_PRUNE_SCRIPT="$ROOT/scripts/prune-target.sh"
# Only inspect the workspace just built. Checking both here would throttle
# Desktop before its first build when running in combined mode.
SERVER_CMD='cargo build -p rushdino-cli --bin rushdino && { RUSHDINO_PRUNE_WORKSPACE=root "$RUSHDINO_PRUNE_SCRIPT" auto || true; } && cd "$HOME" && exec "$RUSHDINO_SERVER_BIN_PATH" start --foreground'
export RUSHDINO_SERVER_BIN_PATH="$ROOT/target/debug/rushdino"

prune_server() {
  if [[ -x "$RUSHDINO_PRUNE_SCRIPT" ]]; then
    (cd "$ROOT" && RUSHDINO_PRUNE_WORKSPACE=root "$RUSHDINO_PRUNE_SCRIPT" auto) || true
  fi
}

# Cargo can persist a failed rustc target query across watcher restarts.
export CARGO_CACHE_RUSTC_INFO="${CARGO_CACHE_RUSTC_INFO:-0}"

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

DEV_ENV_FILE="${RUSHDINO_DEV_ENV:-${TMPDIR:-/tmp}/rushdino-dev-server.env}"

read_env_value() {
  local file="$1"
  local key="$2"
  [[ -f "$file" ]] || return 1
  local line
  while IFS= read -r line || [[ -n "$line" ]]; do
    case "$line" in
      "${key}="*)
        printf '%s\n' "${line#*=}"
        return 0
        ;;
    esac
  done <"$file"
  return 1
}

generate_secret() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 32
  else
    python3 -c 'import secrets; print(secrets.token_hex(32))'
  fi
}

write_dev_env() {
  local url="$1"
  local secret="$2"
  (
    umask 077
    mkdir -p "$(dirname "$DEV_ENV_FILE")"
    printf 'RUSHDINO_URL=%s\nRUSH_DINO_API_SECRET=%s\n' "$url" "$secret" >"$DEV_ENV_FILE"
  )
}

run_desktop() {
  cd "$ROOT/crates/desktop"
  local args=(run)
  if [[ -x "$RUSHDINO_PRUNE_SCRIPT" ]]; then
    args+=(--config 'target."cfg(all())".runner = ["bash", "../../scripts/run.sh", "--launch-built-desktop"]')
  fi
  if [[ "${#EXTRA_ARGS[@]}" -gt 0 ]]; then
    args+=("${EXTRA_ARGS[@]}")
  fi
  if [[ "$RUN_ONCE" == "1" ]]; then
    echo "[run] Desktop:   single run (--once)"
    cargo "${args[@]}"
    return 0
  fi

  echo "[run] Desktop watch: crates/desktop/{src,native,dino,assets,build.rs,Cargo.toml} and shared landing assets"
  local run_cmd='exec cargo' arg quoted
  for arg in "${args[@]}"; do
    printf -v quoted '%q' "$arg"
    run_cmd+=" $quoted"
  done

  local watch_args=(-d 0.25 --why)
  if [[ -t 1 && -n "${TERM:-}" && "${TERM:-}" != "dumb" ]]; then
    watch_args+=(-c)
  fi

  cargo watch \
    "${watch_args[@]}" \
    -w src \
    -w native \
    -w dino \
    -w assets \
    -w ../../landing/public/logos \
    -w ../../landing/public/app-icon.png \
    -w build.rs \
    -w Cargo.toml \
    -s "$run_cmd"
}

if [[ "$MODE" == "server" ]]; then
  API_PORT="${RUSHDINO_PORT:-28848}"
  if [[ -n "${RUSH_DINO_API_SECRET:-}" ]]; then
    SECRET="$RUSH_DINO_API_SECRET"
  elif [[ "$RESET_STATE" != "1" ]] && SECRET="$(read_env_value "$DEV_ENV_FILE" RUSH_DINO_API_SECRET 2>/dev/null)" && [[ -n "$SECRET" ]]; then
    :
  else
    SECRET="$(generate_secret)"
  fi

  SERVER_URL="http://127.0.0.1:${API_PORT}"
  unset RUSHDINO_URL RUSHDINO_SERVER
  export RUSH_DINO_API_SECRET="$SECRET"
  write_dev_env "$SERVER_URL" "$SECRET"

  SERVER_BIN="${RUSHDINO_SERVER_BIN:-$ROOT/target/debug/rushdino}"

  echo "[run] API:       $SERVER_URL"
  echo "[run] Env file:  $DEV_ENV_FILE"
  if [[ "$PAIR_MODE" == "1" ]]; then
    echo "[run] Pair mode: RUSHDINO_HOME=$PAIR_HOME"
    echo "[run] Approve:   RUSHDINO_HOME=\"$PAIR_HOME\" \"$SERVER_BIN\" pair approve <CODE>"
    echo "[run] Or paste:  RUSHDINO_HOME=\"$PAIR_HOME\" \"$SERVER_BIN\" connect-code --url $SERVER_URL"
  fi

  if [[ "$RUN_ONCE" == "1" ]]; then
    if [[ ! -x "$SERVER_BIN" ]]; then
      echo "[run] Building rushdino-cli…"
      (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
    fi
    prune_server
    if [[ "$PAIR_MODE" == "1" ]]; then
      RUSHDINO_HOME="$PAIR_HOME" "$SERVER_BIN" init >/dev/null
      export RUSHDINO_HOME="$PAIR_HOME"
    fi
    echo "[run] Starting server (--once) on ${SERVER_URL}…"
    cd "$HOME"
    RUSHDINO_HOST=127.0.0.1 \
    RUSHDINO_PORT="$API_PORT" \
    RUSH_DINO_API_SECRET="$SECRET" \
    RUST_LOG="${RUST_LOG:-info}" \
      exec "$SERVER_BIN" start --foreground
  fi

  echo "[run] Ensuring rushdino-cli is built…"
  (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
  if [[ "$PAIR_MODE" == "1" ]]; then
    RUSHDINO_HOME="$PAIR_HOME" "$ROOT/target/debug/rushdino" init >/dev/null
    export RUSHDINO_HOME="$PAIR_HOME"
  fi

  echo "[run] Server watch: crates/{agent,auth,catalog,cli,common,providers,security,server}, Cargo.toml"
  cd "$ROOT"
  RUSHDINO_HOST=127.0.0.1 \
  RUSHDINO_PORT="$API_PORT" \
  RUSH_DINO_API_SECRET="$SECRET" \
  RUST_LOG="${RUST_LOG:-info}" \
    exec cargo watch \
      -d 0.3 \
      --why \
      -w crates/agent \
      -w crates/auth \
      -w crates/catalog \
      -w crates/cli \
      -w crates/common \
      -w crates/providers \
      -w crates/security \
      -w crates/server \
      -w Cargo.toml \
      -s "$SERVER_CMD"
fi

if [[ "$MODE" == "desktop" ]]; then
  if [[ "$PAIR_MODE" == "1" ]]; then
    PAIR_TARGET_URL="${RUSHDINO_URL:-}"
    if [[ -z "$PAIR_TARGET_URL" ]]; then
      PAIR_TARGET_URL="$(read_env_value "$DEV_ENV_FILE" RUSHDINO_URL 2>/dev/null || true)"
    fi
    unset RUSHDINO_URL RUSH_DINO_API_SECRET
    if [[ -n "$PAIR_TARGET_URL" ]]; then
      echo "[run] Pair mode: enter $PAIR_TARGET_URL in RushDino Desktop"
    else
      echo "[run] Pair mode: enter your server URL in RushDino Desktop"
    fi
    echo "[run] Servers:   $RUSHDINO_DESKTOP_SERVERS_PATH"
  else
    if [[ -z "${RUSHDINO_URL:-}" ]]; then
      RUSHDINO_URL="$(read_env_value "$DEV_ENV_FILE" RUSHDINO_URL 2>/dev/null || true)"
    fi
    if [[ -z "${RUSH_DINO_API_SECRET:-}" ]]; then
      RUSH_DINO_API_SECRET="$(read_env_value "$DEV_ENV_FILE" RUSH_DINO_API_SECRET 2>/dev/null || true)"
    fi
    if [[ -z "${RUSHDINO_URL:-}" ]]; then
      echo "[run] No running dev server found ($DEV_ENV_FILE). Start one with: ./scripts/run.sh --server (or set RUSHDINO_URL)." >&2
      exit 1
    fi
    export RUSHDINO_URL
    export RUSH_DINO_API_SECRET
    if ! curl -fsS "${RUSHDINO_URL}/healthz" >/dev/null 2>&1; then
      echo "[run] Warning: server not reachable at ${RUSHDINO_URL} yet" >&2
    fi
    echo "[run] API:       $RUSHDINO_URL"
  fi
  echo "[run] Dev state: $RUSHDINO_DESKTOP_DEV_STATE"
  run_desktop
  exit 0
fi

# Combined mode (MODE=both)
SERVER_PID=""
TAIL_PID=""
SERVER_LOG="${TMPDIR:-/tmp}/rushdino-dev-server.log"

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
  if [[ -n "${RUSHDINO_PORT:-}" ]]; then
    API_PORT="$RUSHDINO_PORT"
  else
    read -r API_PORT < <(
      python3 -c '
import socket
s = socket.socket(); s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
'
    )
  fi

  SECRET="${RUSH_DINO_API_SECRET:-$(generate_secret)}"

  export RUSHDINO_URL="http://127.0.0.1:${API_PORT}"
  export RUSH_DINO_API_SECRET="$SECRET"

  SERVER_BIN="${RUSHDINO_SERVER_BIN:-$ROOT/target/debug/rushdino}"
  : >"$SERVER_LOG"

  if [[ "$DESKTOP_ONLY" == "1" ]]; then
    if [[ ! -x "$SERVER_BIN" ]]; then
      echo "[run] Building rushdino-cli…"
      (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
    fi
    prune_server
    if [[ "$PAIR_MODE" == "1" ]]; then
      env -u RUSHDINO_URL -u RUSHDINO_SERVER RUSHDINO_HOME="$PAIR_HOME" "$SERVER_BIN" init >/dev/null
    fi
    echo "[run] Starting server on ${RUSHDINO_URL}…"
    (
      cd "$HOME"
      unset RUSHDINO_URL RUSHDINO_SERVER
      if [[ "$PAIR_MODE" == "1" ]]; then
        export RUSHDINO_HOME="$PAIR_HOME"
      fi
      RUSHDINO_HOST=127.0.0.1 \
      RUSHDINO_PORT="$API_PORT" \
      RUSH_DINO_API_SECRET="$SECRET" \
      RUST_LOG="${RUST_LOG:-info}" \
        exec "$SERVER_BIN" start --foreground
    ) >"$SERVER_LOG" 2>&1 </dev/null &
    SERVER_PID="$!"
  else
    echo "[run] Ensuring rushdino-cli is built…"
    (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
    if [[ "$PAIR_MODE" == "1" ]]; then
      env -u RUSHDINO_URL -u RUSHDINO_SERVER RUSHDINO_HOME="$PAIR_HOME" "$ROOT/target/debug/rushdino" init >/dev/null
    fi
    echo "[run] Starting watched server on ${RUSHDINO_URL}…"
    (
      cd "$ROOT"
      unset RUSHDINO_URL RUSHDINO_SERVER
      if [[ "$PAIR_MODE" == "1" ]]; then
        export RUSHDINO_HOME="$PAIR_HOME"
      fi
      RUSHDINO_HOST=127.0.0.1 \
      RUSHDINO_PORT="$API_PORT" \
      RUSH_DINO_API_SECRET="$SECRET" \
      RUST_LOG="${RUST_LOG:-info}" \
        exec cargo watch \
          -d 0.3 \
          --why \
          -w crates/agent \
          -w crates/auth \
          -w crates/catalog \
          -w crates/cli \
          -w crates/common \
          -w crates/providers \
          -w crates/security \
          -w crates/server \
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
      echo "[run] Backend exited unexpectedly. Recent log:" >&2
      tail -n 40 "$SERVER_LOG" >&2 || true
      exit 1
    fi
    if grep -qE '^\[Finished running\. Exit status: [1-9]' "$SERVER_LOG" 2>/dev/null; then
      echo "[run] Backend build/start failed. Recent log:" >&2
      tail -n 40 "$SERVER_LOG" >&2 || true
      exit 1
    fi
    sleep 0.1
  done

  if [[ "$HEALTHY" != "1" ]]; then
    echo "[run] Timed out waiting for ${RUSHDINO_URL}/healthz. Recent log:" >&2
    tail -n 40 "$SERVER_LOG" >&2 || true
    exit 1
  fi
fi

if [[ "$PAIR_MODE" == "1" ]]; then
  PAIR_TARGET_URL="$RUSHDINO_URL"
  unset RUSHDINO_URL RUSH_DINO_API_SECRET
  echo "[run] Pair mode: enter $PAIR_TARGET_URL in RushDino Desktop"
  echo "[run] Approve:   RUSHDINO_HOME=\"$PAIR_HOME\" \"$ROOT/target/debug/rushdino\" pair approve <CODE>"
  echo "[run] Or paste:  RUSHDINO_HOME=\"$PAIR_HOME\" \"$ROOT/target/debug/rushdino\" connect-code --url $PAIR_TARGET_URL"
  echo "[run] Servers:   $RUSHDINO_DESKTOP_SERVERS_PATH"
else
  echo "[run] API:       $RUSHDINO_URL"
fi
echo "[run] Server log:$SERVER_LOG"
echo "[run] Dev state: $RUSHDINO_DESKTOP_DEV_STATE"
if [[ "$DESKTOP_ONLY" == "1" ]]; then
  echo "[run] Server:    static"
else
  echo "[run] Server watch: crates/{agent,auth,catalog,cli,common,providers,security,server}, Cargo.toml"
fi

run_desktop
