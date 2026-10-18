#!/usr/bin/env bash
# Run a .claude/launch.json configuration inside a worktree, in the foreground.
#
#   scripts/worktree/start.sh <configuration> [--worktree <path>]
#
# Reads launch.json from the worktree, else from the main checkout. PORT is the configuration's
# port; when that port is busy, a free one is used unless "autoPort" is false or the port is
# written into runtimeArgs or env, which would ignore PORT. The worktree defaults to the current checkout.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

name="" worktree=""
while (($#)); do
  case "$1" in
    --worktree) worktree="${2:?--worktree needs a path}"; shift 2 ;;
    *) [[ -z "$name" ]] || die "unexpected argument: $1"; name="$1"; shift ;;
  esac
done
[[ -n "$name" ]] || die "usage: start.sh <configuration> [--worktree <path>]"
if [[ -z "$worktree" ]]; then
  worktree="$(git rev-parse --show-toplevel 2>/dev/null)" || die "not inside a Git repository"
fi
[[ -d "$worktree" ]] || die "$worktree does not exist"
worktree="$(cd "$worktree" && pwd -P)"
root="$(cd "$worktree" && repo_root)"

launch="$worktree/.claude/launch.json"
[[ -f "$launch" ]] || launch="$root/.claude/launch.json"
[[ -f "$launch" ]] || die "no .claude/launch.json in $worktree or $root"

# Prints NUL-separated: port, cwd, then KEY=VALUE env entries, "--", then the argv.
plan="$(mktemp)"
trap 'rm -f "$plan"' EXIT
python3 - "$launch" "$name" >"$plan" <<'PY' || exit 1
import json, re, socket, sys

# A ${PORT:-N} default still follows PORT, so it is not a hard-coded port.
DEFAULT = re.compile(r"\$\{PORT:?-\d+\}")

path, name = sys.argv[1], sys.argv[2]
with open(path) as file:
    configs = json.load(file).get("configurations", [])
config = next((c for c in configs if c.get("name") == name), None)
if config is None:
    names = ", ".join(c.get("name", "?") for c in configs)
    sys.exit(f"worktree: no configuration {name!r} in {path} (have: {names})")
if "runtimeExecutable" not in config:
    sys.exit(f"worktree: configuration {name!r} has no runtimeExecutable")

def free(port):
    with socket.socket() as probe:
        return probe.connect_ex(("127.0.0.1", port)) != 0

port = int(config.get("port", 3000))
if not free(port):
    if config.get("autoPort") is False:
        sys.exit(f"worktree: port {port} is busy and {name!r} sets autoPort false")
    written = [*config.get("runtimeArgs", []), *config.get("env", {}).values()]
    literal = re.compile(rf"(?<!\d){port}(?!\d)")
    if any(literal.search(DEFAULT.sub("", str(arg))) for arg in written):
        sys.exit(f"worktree: port {port} is busy and {name!r} hard-codes it; read $PORT instead")
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
fields = [str(port), config.get("cwd", ".")]
fields += [f"{k}={v}" for k, v in config.get("env", {}).items()]
fields += ["--", config["runtimeExecutable"], *map(str, config.get("runtimeArgs", []))]
sys.stdout.write("".join(f + "\0" for f in fields))
PY

fields=()
while IFS= read -r -d '' field; do
  fields+=("$field")
done <"$plan"

port="${fields[0]}"
cwd="${fields[1]}"
envs=()
i=2
while [[ "${fields[$i]}" != "--" ]]; do
  envs+=("${fields[$i]}")
  i=$((i + 1))
done
argv=("${fields[@]:$((i + 1))}")

cd "$worktree/$cwd"
log "$name on http://localhost:$port in $worktree"
rm -f "$plan"
trap - EXIT
exec env "PORT=$port" ${envs[@]+"${envs[@]}"} "${argv[@]}"
