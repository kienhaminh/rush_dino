#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: ./scripts/release.sh <major|minor|patch> [--latest|--beta]
       ./scripts/release.sh patch --publish
       ./scripts/release.sh --beta

  major|minor|patch  Bump the version and open a release pull request into main.
  --latest           Prepare a stable release (default).
  --publish          Merge the tested patch PR and publish a desktop build for this machine.
  --beta             With bump: request the next version as beta (e.g. 0.1.0 -> v0.1.1-beta.1).
                     Alone: request the current version as beta, no bump (e.g. 0.1.0 -> v0.1.0-beta.1).
EOF
}

die() {
  printf '%s\n' "$*" >&2
  exit 1
}

VERSION_FILE_TARGETS=()
VERSION_FILE_BACKUPS=()

backup_version_file() {
  local target="$1"
  local backup

  backup="$(mktemp)"
  cp "$target" "$backup"
  VERSION_FILE_TARGETS+=("$target")
  VERSION_FILE_BACKUPS+=("$backup")
}

rollback_version_files() {
  local i
  if [[ -z "${VERSION_FILE_TARGETS[0]:-}" ]]; then
    return
  fi
  for i in "${!VERSION_FILE_TARGETS[@]}"; do
    if [[ -n "${VERSION_FILE_BACKUPS[$i]:-}" && -f "${VERSION_FILE_BACKUPS[$i]}" && -n "${VERSION_FILE_TARGETS[$i]:-}" ]]; then
      cp "${VERSION_FILE_BACKUPS[$i]}" "${VERSION_FILE_TARGETS[$i]}"
      rm -f "${VERSION_FILE_BACKUPS[$i]}"
    fi
  done
}

cleanup_release_state() {
  local exit_code="$1"
  local i

  if [[ "$exit_code" -ne 0 ]]; then
    rollback_version_files
  elif [[ -n "${VERSION_FILE_BACKUPS[0]:-}" ]]; then
    for i in "${!VERSION_FILE_BACKUPS[@]}"; do
      rm -f "${VERSION_FILE_BACKUPS[$i]}"
    done
  fi
}

cleanup_on_exit() {
  cleanup_release_state "$1"
  if [[ "${PUBLISH_MODE:-false}" == true && -n "${START_BRANCH:-}" && "${BRANCH_CREATED:-false}" == true ]]; then
    if git switch "$START_BRANCH"; then
      if [[ "${RELEASE_MERGED:-false}" == true && "$(git rev-parse "refs/heads/$RELEASE_BRANCH")" == "$PUBLISH_HEAD_SHA" ]]; then
        git branch -D "$RELEASE_BRANCH" || printf 'Could not remove local release branch %s\n' "$RELEASE_BRANCH" >&2
      fi
    else
      printf 'Could not restore branch %s; release branch retained\n' "$START_BRANCH" >&2
    fi
  fi
}

require_tool() {
  local tool="$1"
  command -v "$tool" >/dev/null 2>&1 || die "Missing required tool: $tool"
}

parse_args() {
  PUBLISH_MODE=false
  if [[ $# -lt 1 || $# -gt 2 ]]; then
    usage
    exit 1
  fi

  if [[ $# -eq 1 && "$1" == "--beta" ]]; then
    BUMP_MODE="none"
    RELEASE_MODE="beta"
    return
  fi

  BUMP_MODE="$1"
  RELEASE_MODE="stable"

  case "$BUMP_MODE" in
    major|minor|patch)
      if [[ $# -eq 2 ]]; then
        case "$2" in
          --latest) RELEASE_MODE="stable" ;;
          --beta) RELEASE_MODE="beta" ;;
          --publish)
            [[ "$BUMP_MODE" == patch ]] || die "--publish requires patch"
            PUBLISH_MODE=true ;;
          *)
            usage
            exit 1
            ;;
        esac
      fi
      ;;
    *)
      usage
      exit 1
      ;;
  esac
}

prepare_publish_version() {
  local current_version="$1" main_version remote_tags
  [[ "$(git branch --show-current)" == dev ]] || die "--publish requires the dev branch"
  git fetch --no-tags origin '+refs/heads/dev:refs/remotes/origin/dev' '+refs/heads/main:refs/remotes/origin/main'
  [[ "$(git rev-parse HEAD)" == "$(git rev-parse refs/remotes/origin/dev)" ]] || die "dev must match origin/dev"
  PUBLISH_BASE_SHA="$(git rev-parse refs/remotes/origin/main)"
  main_version="$(git show refs/remotes/origin/main:Cargo.toml | sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' | head -n 1)"
  validate_semver "$main_version"
  remote_tags="$(git ls-remote --tags origin)" || die "Could not list origin tags"
  NEXT_PUBLISH_VERSION="$(printf '%s\n' "$remote_tags" | python3 -c '
import re, sys
versions = [tuple(map(int, v.split("."))) for v in sys.argv[1:]]
for line in sys.stdin:
    match = re.search(r"\srefs/tags/(?:desktop-)?v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$", line)
    if match:
        versions.append(tuple(map(int, match.groups())))
major, minor, patch = max(versions)
print(f"{major}.{minor}.{patch + 1}")
' "$current_version" "$main_version")"
}

wait_and_merge_release() {
  local branch="$1" expected_head="$2" tag="$3" state attempt base_now found=false
  # GitHub may take time to attach check runs after PR creation. An empty
  # rollup is not evidence of success, even if branch protection is absent.
  for attempt in {1..60}; do
    state="$(gh pr view "$branch" --json headRefOid,baseRefOid,state,statusCheckRollup)" || die "Could not inspect release PR"
    if printf '%s' "$state" | python3 -c '
import json, sys
p = json.load(sys.stdin)
if p["state"] != "OPEN" or p["headRefOid"] != sys.argv[1] or p["baseRefOid"] != sys.argv[2]:
    sys.exit(2)
sys.exit(0 if any(c.get("workflowName") == "Release" and c.get("name") == "verify"
                  for c in p["statusCheckRollup"]) else 1)
' "$expected_head" "$PUBLISH_BASE_SHA"; then
      found=true
      break
    else
      case $? in
        1) sleep 10 ;;
        *) die "Release PR head, base, or state changed; refusing to merge" ;;
      esac
    fi
  done
  [[ "$found" == true ]] || die "Timed out waiting for release PR checks to appear"
  gh pr checks "$branch" --watch --fail-fast || die "Release PR checks did not pass"
  # gh pr checks selects the current run when a PR edit superseded an older one.
  local current_checks
  current_checks="$(gh pr checks "$branch" --json workflow,name,bucket)" || die "Could not recheck release jobs"
  printf '%s' "$current_checks" | python3 -c '
import json, sys
checks = json.load(sys.stdin)
qa_passed = any(c["workflow"] == "Release" and c["name"] == "verify" and c["bucket"] == "pass" for c in checks)
sys.exit(0 if qa_passed and all(c["bucket"] in ("pass", "skipping") for c in checks) else 1)
' || die "Current release checks did not pass"
  state="$(gh pr view "$branch" --json headRefOid,baseRefOid,state)" || die "Could not recheck release PR"
  printf '%s' "$state" | python3 -c '
import json, sys
p = json.load(sys.stdin)
sys.exit(0 if p["state"] == "OPEN" and p["headRefOid"] == sys.argv[1] and p["baseRefOid"] == sys.argv[2] else 1)
' "$expected_head" "$PUBLISH_BASE_SHA" || die "Release PR changed before merge"
  base_now="$(git ls-remote --heads origin refs/heads/main)" || die "Could not verify origin/main"
  [[ "$base_now" == "$PUBLISH_BASE_SHA"$'\t'refs/heads/main ]] || die "origin/main changed; refusing to merge"
  ensure_tag_absent "desktop-$tag"
  gh pr merge "$branch" --merge --match-head-commit "$expected_head" || die "Release PR merge failed"
  # A merge queue may accept the request without merging immediately.
  for attempt in {1..60}; do
    state="$(gh pr view "$branch" --json headRefOid,state,mergeCommit)" || die "Could not verify release PR merge"
    if printf '%s' "$state" | python3 -c '
import json, sys
p = json.load(sys.stdin)
if p["headRefOid"] != sys.argv[1] or p["state"] not in ("OPEN", "MERGED"):
    sys.exit(2)
sys.exit(0 if p["state"] == "MERGED" else 1)
' "$expected_head"; then
      RELEASE_MERGED=true
      PUBLISH_MERGE_SHA="$(printf '%s' "$state" | python3 -c 'import json,sys; print(json.load(sys.stdin)["mergeCommit"]["oid"])')" || die "Missing release merge commit"
      return
    else
      case $? in
        1) sleep 10 ;;
        *) die "Release PR changed before merging" ;;
      esac
    fi
  done
  die "Release PR merge was requested but has not completed; inspect it before retrying"
}

validate_semver() {
  local version="$1"
  [[ "$version" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || die "Invalid semver version: $version"
}

bump_version() {
  local current_version="$1"
  local bump_mode="$2"
  local major minor patch

  validate_semver "$current_version"
  IFS=. read -r major minor patch <<<"$current_version"

  case "$bump_mode" in
    major)
      major=$((major + 1))
      minor=0
      patch=0
      ;;
    minor)
      minor=$((minor + 1))
      patch=0
      ;;
    patch)
      patch=$((patch + 1))
      ;;
    *)
      die "Invalid bump mode: $bump_mode"
      ;;
  esac

  printf '%s.%s.%s\n' "$major" "$minor" "$patch"
}

format_tag() {
  local version="$1"

  validate_semver "$version"
  printf 'v%s\n' "$version"
}

# Find the next available beta tag for a version, auto-incrementing the beta
# number if prior betas already exist locally or on origin.
next_beta_tag() {
  local version="$1"
  local n=1 tag rc

  validate_semver "$version"

  while true; do
    tag="v${version}-beta.${n}"

    # Skip if the tag exists locally.
    git rev-parse -q --verify "refs/tags/$tag" >/dev/null 2>&1 && { n=$((n + 1)); continue; }

    # Check remote; exit code 2 means "not found" (--exit-code), anything
    # else is an unexpected error.
    git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1 && rc=0 || rc=$?
    [[ $rc -eq 0 ]] && { n=$((n + 1)); continue; }
    [[ $rc -ne 2 ]] && die "Could not verify remote tag '$tag' (git ls-remote exit code: $rc)"

    break
  done

  printf '%s\n' "$tag"
}

read_workspace_version() {
  local cargo_toml="$1"
  local version_line

  version_line="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$cargo_toml" | head -n 1)"
  [[ -n "$version_line" ]] || die "Could not read workspace version from $cargo_toml"
  printf '%s\n' "$version_line"
}

update_workspace_version() {
  local cargo_toml="$1"
  local new_version="$2"

  validate_semver "$new_version"
  backup_version_file "$cargo_toml"

  # Slurp the file (-0), locate the [workspace.package] section, skip lines
  # that don't start a new section (negative lookahead (?!^\[) with /m), then
  # replace only the version value using \K to avoid re-matching the prefix.
  perl -0pi -e 's/\[workspace\.package\]\n((?:(?!^\[).*\n)*)version = "\K[^"]+/'"$new_version"'/m' "$cargo_toml"
}

update_desktop_version() {
  local repo_root="$1"
  local new_version="$2"
  local desktop_dir="$repo_root/crates/desktop"
  local desktop_toml="$desktop_dir/Cargo.toml"
  local desktop_lock="$desktop_dir/Cargo.lock"
  local info_plist="$desktop_dir/assets/macos/Info.plist"

  validate_semver "$new_version"

  if [[ -f "$desktop_toml" ]]; then
    backup_version_file "$desktop_toml"
    perl -0pi -e 's/\[package\]\n((?:(?!^\[).*\n)*)version = "\K[^"]+/'"$new_version"'/m' "$desktop_toml"
  fi

  if [[ -f "$info_plist" ]]; then
    backup_version_file "$info_plist"
    python3 - "$info_plist" "$new_version" <<'PY'
import plistlib, sys
from pathlib import Path
plist_path = Path(sys.argv[1])
version = sys.argv[2]
with plist_path.open("rb") as fh:
    data = plistlib.load(fh)
data["CFBundleShortVersionString"] = version
with plist_path.open("wb") as fh:
    plistlib.dump(data, fh, sort_keys=False)
PY
  fi

  if [[ -f "$desktop_lock" ]]; then
    backup_version_file "$desktop_lock"
    (cd "$desktop_dir" && cargo update -p rushdino-desktop --offline)
  fi
}

ensure_clean_tree() {
  [[ -z "$(git status --porcelain)" ]] || die "Working tree must be clean before releasing"
}

ensure_not_detached() {
  git symbolic-ref --quiet HEAD >/dev/null 2>&1 || die "HEAD is detached; checkout a branch before releasing"
}

ensure_tag_absent() {
  local tag="$1" rc

  git rev-parse -q --verify "refs/tags/$tag" >/dev/null 2>&1 && die "Tag already exists locally: $tag"

  # --exit-code: exits 0 if ref found, 2 if not found, 128+ on error.
  # Treat anything other than 0 (exists) or 2 (absent) as a network failure.
  git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1 && rc=0 || rc=$?
  [[ $rc -eq 0 ]] && die "Tag already exists on origin: $tag"
  [[ $rc -ne 2 ]] && die "Could not verify remote tag '$tag' (git ls-remote exit code: $rc)"
  return 0
}

run_release() {
  local repo_root cargo_toml current_version next_version tag release_branch title criticality_choice rel_path rc

  repo_root="$(cd "$(dirname "$0")/.." && pwd)"
  cargo_toml="$repo_root/Cargo.toml"

  cd "$repo_root"
  require_tool git
  require_tool gh
  require_tool cargo
  require_tool perl
  require_tool python3

  ensure_clean_tree
  ensure_not_detached

  current_version="$(read_workspace_version "$cargo_toml")"
  if [[ "$PUBLISH_MODE" == true ]]; then
    START_BRANCH="$(git branch --show-current)"
    prepare_publish_version "$current_version"
    next_version="$NEXT_PUBLISH_VERSION"
  elif [[ "$BUMP_MODE" == "none" ]]; then
    next_version="$current_version"
  else
    next_version="$(bump_version "$current_version" "$BUMP_MODE")"
  fi
  if [[ "$RELEASE_MODE" == "beta" ]]; then
    tag="$(next_beta_tag "$next_version")"
  else
    tag="$(format_tag "$next_version")"
    ensure_tag_absent "$tag"
  fi

  release_branch="release/$tag"
  RELEASE_BRANCH="$release_branch"
  if [[ "$PUBLISH_MODE" == true ]]; then
    git ls-remote --exit-code --heads origin "refs/heads/$release_branch" >/dev/null 2>&1 && rc=0 || rc=$?
    [[ "$rc" -eq 2 ]] || die "Release branch already exists on origin or could not be checked: $release_branch"
  fi
  title="Release $tag"
  criticality_choice=""
  if [[ "$PUBLISH_MODE" != true ]]; then
    read -r -p "Is this a critical update that users cannot skip? [y/N] " criticality_choice || criticality_choice=""
  fi
  case "$criticality_choice" in
    [yY]|[yY][eE][sS]) title="[CRITICAL] $title" ;;
  esac

  git switch -c "$release_branch"
  BRANCH_CREATED=true
  if [[ "$PUBLISH_MODE" == true ]]; then
    if ! git merge --no-edit "$PUBLISH_BASE_SHA"; then
      git merge --abort || true
      die "Could not merge origin/main into the release branch; resolve the divergence before releasing"
    fi
  fi
  if [[ "$BUMP_MODE" != "none" ]]; then
    backup_version_file "$repo_root/Cargo.lock"
    update_workspace_version "$cargo_toml" "$next_version"
    update_desktop_version "$repo_root" "$next_version"
  fi

  if [[ "$BUMP_MODE" != "none" ]]; then
    cargo update --manifest-path "$cargo_toml" --workspace --offline
  fi

  if [[ -f "$repo_root/CHANGELOG.md" && -f "$repo_root/scripts/changelog.py" ]]; then
    backup_version_file "$repo_root/CHANGELOG.md"
    python3 "$repo_root/scripts/changelog.py" promote "$repo_root/CHANGELOG.md" "$tag"
  fi

  if [[ "$BUMP_MODE" != "none" ]]; then
    local add_paths=(Cargo.toml Cargo.lock)
    for rel_path in crates/desktop/Cargo.toml crates/desktop/Cargo.lock crates/desktop/assets/macos/Info.plist; do
      if [[ -f "$repo_root/$rel_path" ]]; then
        add_paths+=("$rel_path")
      fi
    done
    git -C "$repo_root" add "${add_paths[@]}"
  fi
  if [[ -f "$repo_root/CHANGELOG.md" ]] && ! git -C "$repo_root" diff --quiet -- CHANGELOG.md; then
    git -C "$repo_root" add CHANGELOG.md
  fi
  # A beta of the current version can intentionally leave the manifests unchanged.
  git commit --allow-empty -m "$title"
  PUBLISH_HEAD_SHA="$(git rev-parse HEAD)"
  cleanup_release_state 0
  VERSION_FILE_TARGETS=()
  VERSION_FILE_BACKUPS=()

  local pr_body changelog_notes
  pr_body="Publish $tag from the merge commit after the main branch checks pass."
  changelog_notes=""
  if [[ -f "$repo_root/CHANGELOG.md" && -f "$repo_root/scripts/changelog.py" ]]; then
    changelog_notes="$(python3 "$repo_root/scripts/changelog.py" render "$repo_root/CHANGELOG.md" "$tag")"
  fi
  if [[ -n "$changelog_notes" ]]; then
    pr_body="${pr_body}"$'\n\n'"${changelog_notes}"
  fi

  git push -u origin "$release_branch"
  gh pr create --base main --head "$release_branch" --title "$title" \
    --body "$pr_body"
  if [[ "$PUBLISH_MODE" == true ]]; then
    wait_and_merge_release "$release_branch" "$PUBLISH_HEAD_SHA" "$tag"
    "$repo_root/scripts/local-desktop-release.sh" "$tag" "$PUBLISH_MERGE_SHA" || die "PR merged. Retry the desktop publication with ./scripts/local-desktop-release.sh $tag $PUBLISH_MERGE_SHA"
  fi
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  trap 'cleanup_on_exit $?' EXIT
  parse_args "$@"
  run_release
fi
