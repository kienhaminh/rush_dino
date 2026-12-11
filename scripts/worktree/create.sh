#!/usr/bin/env bash
# Create, or reopen, a worktree for a branch in <repo>/.rushdino/worktrees/<name>.
#
#   scripts/worktree/create.sh <branch> [--base <ref>] [--no-setup]
#
# A new branch starts at --base, resolved where the script runs (default: that checkout's HEAD);
# an existing branch is checked out as is. Gitignored files matching .worktreeinclude are copied
# from the main checkout, then setup.sh runs the repository's setup hook; reopening reruns a setup
# that has not finished. Logs go to stderr; the last stdout line is the path.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

branch="" base="HEAD" setup=1
while (($#)); do
  case "$1" in
    --base) base="${2:?--base needs a ref}"; shift 2 ;;
    --no-setup) setup=0; shift ;;
    *) [[ -z "$branch" ]] || die "unexpected argument: $1"; branch="$1"; shift ;;
  esac
done
[[ -n "$branch" ]] || die "usage: create.sh <branch> [--base <ref>] [--no-setup]"
valid_branch "$branch" || die "$branch is not a valid branch name"
[[ "$base" != -* ]] || die "$base is not a Git ref"

root="$(repo_root)"
path="$root/$WORKTREES_DIR/$(worktree_name "$branch")"

if [[ -d "$path" ]]; then
  current="$(git -C "$path" symbolic-ref --quiet --short HEAD || true)"
  [[ "$current" == "$branch" ]] || die "$path already holds ${current:-a detached HEAD}"
  log "reopening $branch"
  if ((setup)) && ! is_setup_done "$path"; then
    "$(dirname "${BASH_SOURCE[0]}")/setup.sh" "$path" >&2
  fi
  printf '%s\n' "$path"
  exit 0
fi

count="$(git -C "$root" worktree list --porcelain | grep -c '^worktree ')"
((count < 3)) || die "two linked worktrees already exist; reuse an assigned checkout or ask its owner to release one"

exclude="$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)/info/exclude"
mkdir -p "$(dirname "$exclude")"
if ! grep -qxF "$EXCLUDE_LINE" "$exclude" 2>/dev/null; then
  printf '# RushDino worktrees\n%s\n' "$EXCLUDE_LINE" >>"$exclude"
fi

mkdir -p "$root/$WORKTREES_DIR"
if git -C "$root" show-ref --verify --quiet "refs/heads/$branch"; then
  git -C "$root" worktree add --quiet "$path" "$branch" >&2
else
  commit="$(git rev-parse --verify --quiet "$base^{commit}")" \
    || die "$base does not name a commit"
  git -C "$root" worktree add --quiet -b "$branch" "$path" "$commit" >&2
fi
mark_ours "$path"

# Gitignored files only: tracked files already come with the checkout.
if [[ -f "$root/.worktreeinclude" ]]; then
  (cd "$root" && git ls-files --others --ignored --exclude-from=.worktreeinclude) \
    | (cd "$root" && git check-ignore --stdin || true) \
    | while IFS= read -r file; do
        mkdir -p "$path/$(dirname "$file")"
        cp -c -p "$root/$file" "$path/$file" 2>/dev/null || cp -p "$root/$file" "$path/$file"
      done
fi

if ((setup)); then
  "$(dirname "${BASH_SOURCE[0]}")/setup.sh" "$path" >&2
fi
log "created $branch"
printf '%s\n' "$path"
