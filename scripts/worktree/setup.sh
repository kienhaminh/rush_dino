#!/usr/bin/env bash
# Run the repository's setup hook in a worktree; safe to repeat.
#
#   scripts/worktree/setup.sh <worktree-path>
#
# Codex runs this on creation. For a plain Git worktree, run scripts/worktree/setup.sh .
# before the first cargo command. scripts/check.sh also retries missing caches after waiting
# for other checks in this repository without copying Cargo config. Explicit setup copies a
# missing main-checkout Cargo config. Existing target directories and Cargo configs stay intact.
# On macOS we clone debug dependencies for both workspaces and matching local crates for
# the root workspace. Desktop keeps only external dependencies because moving its checkout
# changes Cargo’s path hash for ../video, invalidating the application.
# A different lockfile, workspace manifest, toolchain or local config disables local reuse.
# Cargo rebuilds changed crates, their dependents and tests embedding checkout paths.
# Build each workspace on the main checkout first. Keep target directories private per branch.
#
# The hook is .rushdino/hooks/worktree-setup as committed in that worktree. It runs with the
# worktree as its working directory, RUSHDINO_WORKTREE set to it and RUSHDINO_WORKTREE_SOURCE set
# to the main checkout. A repository without the hook needs no setup.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

path="${1:?usage: setup.sh <worktree-path>}"
[[ -d "$path" ]] || die "$path does not exist"
path="$(cd "$path" && pwd -P)"
root="$(cd "$path" && repo_root)"
hook="$path/.rushdino/hooks/worktree-setup"

if [[ ! -e "$hook" ]]; then
  log "no setup hook"
else
  [[ -x "$hook" ]] || die "$hook is not executable"
  log "running setup hook"
  (cd "$path" && RUSHDINO_WORKTREE="$path" RUSHDINO_WORKTREE_SOURCE="$root" "$hook")
fi
mark_setup_done "$path"
