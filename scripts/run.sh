#!/usr/bin/env bash
# Live cargo-watch dev runner for RushDino Server and GPUI Desktop (`crates/desktop`).
#
#   scripts/run.sh [--server | --desktop] [--reset] [--clean-db] [--desktop-only] [--once] [--fast] [--pair] [cargo-run-args...]
#
# Runs independent `cargo-watch` loops (root `target/` for backend crates,
# and `crates/desktop/target/` for the GPUI UI and its assets) with fixed
# API port + HMAC secret and persistent UI state across reloads.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

auto_prune_target_bg() {
  local scope="${1:-both}"
  [[ -x "$ROOT/scripts/prune-target.sh" ]] || return 0
  ("$ROOT/scripts/prune-target.sh" auto --quiet --target "$scope" >/dev/null 2>&1 </dev/null &)
}

stop_pid_file() {
  local pid_file="${1:-}"
  [[ -n "$pid_file" && -f "$pid_file" ]] || return 0
  local pid
  pid="$(tr -d '[:space:]' <"$pid_file" 2>/dev/null || true)"
  rm -f "$pid_file"
  [[ "$pid" =~ ^[0-9]+$ ]] || return 0
  if ! kill -0 "$pid" >/dev/null 2>&1; then
    return 0
  fi
  kill -TERM -- "-$pid" >/dev/null 2>&1 || kill -TERM "$pid" >/dev/null 2>&1 || true
  for _ in $(seq 1 20); do
    if ! kill -0 "$pid" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.1
  done
  kill -KILL -- "-$pid" >/dev/null 2>&1 || kill -KILL "$pid" >/dev/null 2>&1 || true
}

# Cargo invokes this runner only after a successful Desktop build, with
# the resolved executable and original app arguments. Release the cleanup
# lease before starting the long-lived app.
if [[ "${1:-}" == --launch-built-desktop ]]; then
  shift
  if [[ -n "${RUSHDINO_DESKTOP_PID_FILE:-}" ]]; then
    stop_pid_file "$RUSHDINO_DESKTOP_PID_FILE"
    desktop_log="${RUSHDINO_DESKTOP_LOG:-${TMPDIR:-/tmp}/rushdino-dev-desktop.log}"
    python3 - "$RUSHDINO_DESKTOP_PID_FILE" "$desktop_log" "$ROOT" "$@" <<'PY'
import os, subprocess, sys

pid_file, log_path, root_dir, *cmd = sys.argv[1:]
with open(log_path, "ab") as log_fh:
    proc = subprocess.Popen(
        cmd,
        stdin=subprocess.DEVNULL,
        stdout=log_fh,
        stderr=subprocess.STDOUT,
        close_fds=True,
        start_new_session=True,
    )
tmp = f"{pid_file}.tmp.{os.getpid()}"
with open(tmp, "w", encoding="utf-8") as fh:
    fh.write(f"{proc.pid}\n")
os.replace(tmp, pid_file)
prune_script = os.path.join(root_dir, "scripts", "prune-target.sh")
if os.access(prune_script, os.X_OK):
    subprocess.Popen(
        [prune_script, "auto", "--quiet", "--target", "desktop"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        close_fds=True,
        start_new_session=True,
    )
PY
    exit 0
  fi
  exec "$@"
fi

MODE="both"
SET_SERVER=0
SET_DESKTOP=0
RESET_STATE=0
CLEAN_DB=0
DESKTOP_ONLY=0
RUN_ONCE=0
FAST_MODE=0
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
  --clean-db      Wipe SQLite sessions.db upfront and auto-reset/re-migrate on migration conflicts
  --desktop-only  Combined mode only: run server statically without watching backend crates
  --once          Run without cargo-watch (in combined mode, also runs server statically)
  --fast          Enable Cargo incremental compilation; disables sccache for faster rebuilds at extra disk cost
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
    --clean-db)
      CLEAN_DB=1
      ;;
    --desktop-only)
      DESKTOP_ONLY=1
      ;;
    --once)
      RUN_ONCE=1
      ;;
    --fast)
      FAST_MODE=1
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

if [[ "$CLEAN_DB" == "1" && "$MODE" == "desktop" ]]; then
  echo "[run] Error: --clean-db cannot be used with --desktop (no server is started)." >&2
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
SERVER_SUBCMD="start --foreground"
if [[ "$CLEAN_DB" == "1" ]]; then
  SERVER_SUBCMD="dev"
fi
SERVER_CMD="cargo build -p rushdino-cli --bin rushdino && { [ ! -x \"$ROOT/scripts/prune-target.sh\" ] || (\"$ROOT/scripts/prune-target.sh\" auto --quiet --target root >/dev/null 2>&1 </dev/null &); } && cd \"\$HOME\" && exec \"\$RUSHDINO_SERVER_BIN_PATH\" $SERVER_SUBCMD"
export RUSHDINO_SERVER_BIN_PATH="$ROOT/target/debug/rushdino"

clean_dev_db() {
  local db_home="${RUSHDINO_HOME:-$HOME/.rushdino}"
  if [[ "$PAIR_MODE" == "1" ]]; then
    db_home="$PAIR_HOME"
  fi
  rm -f "$db_home/sessions.db" "$db_home/sessions.db-wal" "$db_home/sessions.db-shm"
  echo "[run] Cleaned dev database in $db_home"
}

# Cargo can persist a failed rustc target query across watcher restarts.
export CARGO_CACHE_RUSTC_INFO="${CARGO_CACHE_RUSTC_INFO:-0}"

if [[ "$FAST_MODE" == "1" ]]; then
  export RUSTC_WRAPPER=""
  export CARGO_INCREMENTAL=1
  echo "[run] Fast mode: CARGO_INCREMENTAL=1 (sccache disabled)"
elif [[ -z "${RUSTC_WRAPPER+set}" ]] && ! command -v sccache >/dev/null 2>&1; then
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
  if [[ "$RUN_ONCE" == "1" ]]; then
    unset RUSHDINO_DESKTOP_PID_FILE
    if [[ "${#EXTRA_ARGS[@]}" -gt 0 ]]; then
      args+=("${EXTRA_ARGS[@]}")
    fi
    echo "[run] Desktop:   single run (--once)"
    cargo "${args[@]}"
    return 0
  fi

  args+=(--config 'target."cfg(all())".runner = ["bash", "../../scripts/run.sh", "--launch-built-desktop"]')
  if [[ "${#EXTRA_ARGS[@]}" -gt 0 ]]; then
    args+=("${EXTRA_ARGS[@]}")
  fi
  export RUSHDINO_DESKTOP_PID_FILE="${TMPDIR:-/tmp}/rushdino-dev-desktop-$$.pid"
  export RUSHDINO_DESKTOP_LOG="${RUSHDINO_DESKTOP_LOG:-${TMPDIR:-/tmp}/rushdino-dev-desktop.log}"
  if [[ "$MODE" == "desktop" ]]; then
    trap 'rm -f "$RUSHDINO_DESKTOP_PID_FILE"' EXIT
    trap 'stop_pid_file "$RUSHDINO_DESKTOP_PID_FILE"; exit 130' INT
    trap 'stop_pid_file "$RUSHDINO_DESKTOP_PID_FILE"; exit 143' TERM
    trap 'stop_pid_file "$RUSHDINO_DESKTOP_PID_FILE"; exit 129' HUP
  fi
  echo "[run] Desktop:   build-then-swap (keeps current app open while rebuilding)"
  echo "[run] Desktop log: $RUSHDINO_DESKTOP_LOG"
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
    if [[ "$PAIR_MODE" == "1" ]]; then
      RUSHDINO_HOME="$PAIR_HOME" "$SERVER_BIN" init >/dev/null
      export RUSHDINO_HOME="$PAIR_HOME"
    fi
    echo "[run] Starting server (--once) on ${SERVER_URL}…"
    cd "$HOME"
    if [[ "$CLEAN_DB" == "1" ]]; then
      RUSHDINO_HOST=127.0.0.1 \
      RUSHDINO_PORT="$API_PORT" \
      RUSH_DINO_API_SECRET="$SECRET" \
      RUST_LOG="${RUST_LOG:-info}" \
        exec "$SERVER_BIN" dev --fresh
    fi
    RUSHDINO_HOST=127.0.0.1 \
    RUSHDINO_PORT="$API_PORT" \
    RUSH_DINO_API_SECRET="$SECRET" \
    RUST_LOG="${RUST_LOG:-info}" \
      exec "$SERVER_BIN" start --foreground
  fi

  echo "[run] Ensuring rushdino-cli is built…"
  (cd "$ROOT" && cargo build -p rushdino-cli --bin rushdino)
  auto_prune_target_bg root
  if [[ "$PAIR_MODE" == "1" ]]; then
    RUSHDINO_HOME="$PAIR_HOME" "$ROOT/target/debug/rushdino" init >/dev/null
    export RUSHDINO_HOME="$PAIR_HOME"
  fi
  if [[ "$CLEAN_DB" == "1" ]]; then
    clean_dev_db
  fi

  echo "[run] Server watch: crates/{agent,auth,cli,common,plugins,providers,security,server}, Cargo.toml"
  cd "$ROOT"
  RUSHDINO_HOST=127.0.0.1 \
  RUSHDINO_PORT="$API_PORT" \
  RUSH_DINO_API_SECRET="$SECRET" \
  RUST_LOG="${RUST_LOG:-info}" \
    exec cargo watch \
      -d 0.3 \
      --why \
      -w crates/agent \
      -w crates/cli \
      -w crates/common \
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
  stop_pid_file "${RUSHDINO_DESKTOP_PID_FILE:-}"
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
      if [[ "$CLEAN_DB" == "1" ]]; then
        RUSHDINO_HOST=127.0.0.1 \
        RUSHDINO_PORT="$API_PORT" \
        RUSH_DINO_API_SECRET="$SECRET" \
        RUST_LOG="${RUST_LOG:-info}" \
          exec "$SERVER_BIN" dev --fresh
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
    auto_prune_target_bg root
    if [[ "$PAIR_MODE" == "1" ]]; then
      env -u RUSHDINO_URL -u RUSHDINO_SERVER RUSHDINO_HOME="$PAIR_HOME" "$ROOT/target/debug/rushdino" init >/dev/null
    fi
    if [[ "$CLEAN_DB" == "1" ]]; then
      clean_dev_db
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
          -w crates/cli \
          -w crates/common \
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
  echo "[run] Server watch: crates/{agent,auth,cli,common,plugins,providers,security,server}, Cargo.toml"
fi

run_desktop
