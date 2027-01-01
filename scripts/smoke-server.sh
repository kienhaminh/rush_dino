#!/usr/bin/env bash
# The caller starts the container and owns its cleanup. Only CI prints startup logs.
set -euo pipefail

container=${1:?expected a running container ID}
log_option=${2:-}

log_startup_failure() {
  if [[ $log_option == --logs ]]; then
    docker logs "$container" >&2 || true
  fi
}

wait_for_server() {
  local deadline=$((SECONDS + 90)) url=http://127.0.0.1:28847/healthz
  while ((SECONDS < deadline)); do
    if [[ $(docker inspect --format '{{.State.Running}}' "$container") != true ]]; then
      echo "Smoke test failed: the container exited during startup." >&2
      log_startup_failure
      return 1
    fi
    if docker exec "$container" curl -fs --max-time 2 "$url" | python3 -c '
import json, sys
try:
    health = json.load(sys.stdin)
except ValueError:
    sys.exit(1)
sys.exit(not (health.get("status") == "ok" and health.get("service") == "rushdino"))
'; then
      return 0
    fi
    sleep 1
  done
  echo "Smoke test timed out waiting for $url." >&2
  log_startup_failure
  return 1
}

wait_for_server
database=/data/rushdino/sessions.db
docker exec "$container" test -s "$database"
docker exec "$container" /usr/local/bin/entrypoint.sh --backup
inode=$(docker exec "$container" stat -c %i "$database")
docker restart "$container" >/dev/null
wait_for_server
docker exec "$container" test -s "$database"
if [[ $(docker exec "$container" stat -c %i "$database") != "$inode" ]]; then
  echo "Smoke test failed: the SQLite file was replaced during restart." >&2
  exit 1
fi
