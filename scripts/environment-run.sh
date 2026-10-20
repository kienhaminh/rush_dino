#!/bin/sh
# Builds this checkout and runs it as a runnable environment's service (.rushdino/environment.toml).
# The nested server keeps its home under target/, binds its API on a free port and serves the
# browser workspace on $PORT. It has no provider credentials and is for UI smoke tests only.
set -eu

workspace="${RUSHDINO_ENV_WORKSPACE:?run by a RushDino environment}"
cd "$workspace"
(cd web && bun run build)
cargo build -p rushdino-server
mkdir -p target/environment-home

# The parent proxy forwards the environment hostname unchanged, so the nested web listener
# must accept it as its own operator host rather than route it as one of its environments.
host=""
if [ -n "${RUSHDINO_ENV_URL:-}" ]; then
  host="${RUSHDINO_ENV_URL#*://}"
  host="${host%%/*}"
fi

export RUSHDINO_HOME="$workspace/target/environment-home"
export RUSHDINO_PORT=0
export RUSHDINO_WEB__ENABLED=true
export RUSHDINO_WEB__PORT="$PORT"
export RUSHDINO_WEB__ASSETS_DIR="$workspace/web/dist"
export RUSHDINO_WEB__ALLOWED_HOSTS="[\"$host\"]"
export RUSHDINO_ENVIRONMENTS__PROXY_ENABLED=false
exec target/debug/rushdino-server
