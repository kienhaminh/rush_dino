#!/usr/bin/env bash
# Build the committed dev server locally, smoke test it, then publish it to Docker Hub.
set -euo pipefail

usage() {
  echo "Usage: scripts/publish-server.sh [--no-push]"
}
if (($# > 1)); then usage >&2; exit 2; fi
publish=true
if (($#)); then
  case "$1" in
    --no-push) publish=false ;;
    --help|-h) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
repository=haminhkien98/dinobot
git fetch --no-tags origin '+refs/heads/dev:refs/remotes/origin/dev'
revision=$(git rev-parse --verify 'refs/remotes/origin/dev^{commit}')
version_tag="$repository:git-${revision:0:12}"

scratch=$(mktemp -d "${TMPDIR:-/tmp}/dinobot-release.XXXXXXXX")
container=''
cleanup() {
  if [[ -n "$container" ]]; then
    docker rm -fv "$container" >/dev/null || true
  fi
  rm -rf -- "$scratch"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

echo "Building linux/amd64 from origin/dev at $revision"
git archive "$revision" | docker buildx build --platform linux/amd64 --load \
  --provenance=false --iidfile "$scratch/image-id" \
  --label "org.opencontainers.image.revision=$revision" -f deploy/railway/Dockerfile -
image_id=$(cat "$scratch/image-id")

# Docker keeps this anonymous volume across the restart and removes it with the container.
container=$(docker create --platform linux/amd64 --network none -v /data \
  -e TAILSCALE_ENABLED=false "$image_id")

wait_for_server() {
  local deadline=$((SECONDS + 90)) url=http://127.0.0.1:28847/healthz
  while ((SECONDS < deadline)); do
    if [[ $(docker inspect --format '{{.State.Running}}' "$container") != true ]]; then
      echo "Smoke test failed: the container exited during startup." >&2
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
  return 1
}

echo "Testing server startup and SQLite persistence across restart"
docker start "$container" >/dev/null
wait_for_server
database=/data/rushdino/data.db
docker exec "$container" test -s "$database"
inode=$(docker exec "$container" stat -c %i "$database")
docker restart "$container" >/dev/null
wait_for_server
docker exec "$container" test -s "$database"
if [[ $(docker exec "$container" stat -c %i "$database") != "$inode" ]]; then
  echo "Smoke test failed: the SQLite file was replaced during restart." >&2
  exit 1
fi

docker tag "$image_id" "$version_tag"
echo "Smoke test passed for $version_tag"
if [[ $publish == false ]]; then exit 0; fi

# Promote the exact registry manifest that passed the smoke test to the tag Railway watches.
docker push "$version_tag"
inspect_digest() {
  docker buildx imagetools inspect "$1" --format '{{.Manifest.Digest}}'
}
digest=$(inspect_digest "$version_tag")
reference="$repository@$digest"
docker buildx imagetools inspect "$reference" --raw | python3 -c '
import json, sys
if json.load(sys.stdin)["config"]["digest"] != sys.argv[1]:
    sys.exit("Docker Hub image differs from the tested image.")
' "$image_id"
docker buildx imagetools create --prefer-index=false --tag "$repository:latest" "$reference"
if [[ $(inspect_digest "$repository:latest") != "$digest" ]]; then
  echo "Could not verify $repository:latest at $digest." >&2
  exit 1
fi
echo "Published $repository:latest at $digest (commit $revision)"
