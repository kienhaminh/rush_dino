#!/usr/bin/env bash
# Build the committed dev server locally, smoke test it, then publish it to Docker Hub.
set -euo pipefail

usage() {
  echo "Usage: scripts/publish-server.sh [--no-push] [MAJOR.MINOR.PATCH]"
}
publish=true
version=''
for arg in "$@"; do
  case "$arg" in
    --no-push) publish=false ;;
    --help|-h) usage; exit 0 ;;
    *)
      if [[ -n "$version" ]]; then usage >&2; exit 2; fi
      version=$arg ;;
  esac
done
if [[ ( -z "$version" && "$publish" == true ) || ( -n "$version" && ! "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ) ]]; then
  usage >&2
  exit 2
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
repository=haminhkien98/dinobot
git fetch --no-tags origin '+refs/heads/dev:refs/remotes/origin/dev'
revision=$(git rev-parse --verify 'refs/remotes/origin/dev^{commit}')
version_tag="$repository:$version"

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
if [[ "${RUSHDINO_DOCKER_BUILD:-0}" != 1 ]] &&
  command -v cargo-zigbuild >/dev/null 2>&1 &&
  command -v zig >/dev/null 2>&1 &&
  git cat-file -e "$revision:Cargo.toml" 2>/dev/null; then
  repo_root=$PWD
  mkdir -p "$scratch/src" "$scratch/docker-ctx/prebuilt" "$scratch/docker-ctx/deploy/railway"
  git archive "$revision" | tar -x -C "$scratch/src"
  (
    cd "$scratch/src"
    RUSTC_WRAPPER="${RUSHDINO_RUSTC_WRAPPER:-}" \
      CARGO_TARGET_DIR="$repo_root/target" \
      CARGO_PROFILE_RELEASE_LTO=off \
      CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
      cargo zigbuild --locked --release --target x86_64-unknown-linux-gnu.2.36 -p rushdino-cli
  )
  cp "$repo_root/target/x86_64-unknown-linux-gnu/release/rushdino" "$scratch/docker-ctx/prebuilt/rushdino-amd64"
  cp "$scratch/src/deploy/railway/entrypoint.sh" "$scratch/docker-ctx/deploy/railway/entrypoint.sh"
  docker buildx build --platform linux/amd64 --load \
    --provenance=false --iidfile "$scratch/image-id" \
    --label "org.opencontainers.image.revision=$revision" \
    -f deploy/railway/Dockerfile.prebuilt "$scratch/docker-ctx"
else
  git archive "$revision" | docker buildx build --platform linux/amd64 --load \
    --provenance=false --iidfile "$scratch/image-id" \
    --label "org.opencontainers.image.revision=$revision" -f deploy/railway/Dockerfile -
fi
image_id=$(cat "$scratch/image-id")

# Docker keeps this anonymous volume across the restart and removes it with the container.
if [[ $publish == true ]]; then
  # Docker rejects a duplicate name, serializing releases of this version on this daemon.
  container=$(docker create --name "dinobot-release-$version" --platform linux/amd64 --network none -v /data \
    -e TAILSCALE_ENABLED=false "$image_id")
else
  container=$(docker create --platform linux/amd64 --network none -v /data \
    -e TAILSCALE_ENABLED=false "$image_id")
fi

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

echo "Smoke test passed for $image_id"
if [[ $publish == false ]]; then exit 0; fi
docker tag "$image_id" "$version_tag"

# Verify the public repository exists before treating a tag 404 as absence.
hub_api="https://hub.docker.com/v2/repositories/$repository"
hub_status() {
  curl -sS -o "$scratch/hub-response" -w '%{http_code}' "$1"
}
repo_status=$(hub_status "$hub_api/")
if [[ "$repo_status" != 200 ]]; then
  echo "Cannot verify Docker Hub repository (HTTP $repo_status)." >&2
  exit 1
fi
tag_status=$(hub_status "$hub_api/tags/$version/")
case "$tag_status" in
  200) echo "Checking existing $version_tag for a safe retry" ;;
  404) docker push "$version_tag" ;;
  *) echo "Cannot verify Docker Hub tag (HTTP $tag_status)." >&2; exit 1 ;;
esac

inspect_digest() {
  docker buildx imagetools inspect "$1" --format '{{.Manifest.Digest}}'
}
digest=$(inspect_digest "$version_tag")
reference="$repository@$digest"
docker buildx imagetools inspect "$reference" --raw | python3 -c '
import json, sys
if json.load(sys.stdin)["config"]["digest"] != sys.argv[1]:
    sys.exit("Docker Hub image differs from the tested image; refusing to reuse the version.")
' "$image_id"
if [[ $(inspect_digest "$version_tag") != "$digest" ]]; then
  echo "Docker Hub tag changed during verification." >&2
  exit 1
fi

echo "Published $version_tag at $digest (commit $revision)"
# Piped JSON is used even in a terminal: Railway prioritizes stdin over flags
# whenever stdin is not a terminal. The direct patch excludes staged changes.
python3 -c 'import json, sys; print(json.dumps({"services": {sys.argv[1]: {"source": {"image": sys.argv[2]}}}}))' \
  8e6be664-391d-4a8f-ba7e-90a49f7c95cc "$version_tag" |
  railway environment edit \
    --project 592c0fc2-49f1-4ba9-ad45-e95158cc3bfd \
    --environment 6122bd12-5e5e-4923-a3c5-9cd8cdf3ab50 \
    --message "Deploy server $version" --json |
  python3 -c '
import json, sys
try:
    result = json.load(sys.stdin)
except ValueError:
    sys.exit("Railway returned invalid JSON; deployment was not confirmed.")
if result.get("committed") is not True:
    sys.exit("Railway did not confirm that the deployment change was committed.")
'
echo "Railway production source set to $version_tag"
