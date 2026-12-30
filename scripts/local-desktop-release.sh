#!/usr/bin/env bash
set -euo pipefail

usage() { echo 'Usage: scripts/local-desktop-release.sh vX.Y.Z <merged-main-commit>'; }
die() { echo "local-desktop-release: $*" >&2; exit 1; }
[[ $# == 2 ]] || { usage >&2; exit 1; }
[[ $1 =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || die 'Expected a stable version such as v0.1.4'
version=${1#v}; tag="desktop-$1"
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
for tool in git gh cargo rustc python3 tar; do command -v "$tool" >/dev/null || die "Missing $tool"; done
git fetch --no-tags origin main || die 'Cannot verify origin/main'
commit=$(git rev-parse --verify "$2^{commit}") || die 'Commit not found after fetching origin/main'
git merge-base --is-ancestor "$commit" FETCH_HEAD || die 'Commit is not on origin/main'
repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner) || die 'Cannot determine GitHub repository'
case "$(uname -s):$(uname -m)" in
  Darwin:arm64) target=aarch64-apple-darwin; artifact=rushdino-desktop-macos-aarch64.zip; friendly=RushDino-Mac-Apple-Silicon.zip ;;
  Darwin:x86_64) target=x86_64-apple-darwin; artifact=rushdino-desktop-macos-x86_64.zip; friendly=RushDino-Mac-Intel.zip ;;
  Linux:x86_64) target=x86_64-unknown-linux-gnu; artifact=rushdino-desktop-linux-x86_64.tar.gz; friendly=RushDino-Linux-x64.tar.gz ;;
  MINGW*:x86_64|MSYS*:x86_64) target=x86_64-pc-windows-msvc; artifact=rushdino-desktop-windows-x86_64.exe; friendly=RushDino-Windows-x64.exe ;;
  *) die 'Unsupported native host and architecture' ;;
esac
# Keep the exact packaged bytes for retries: ZIP/DMG timestamps are not reproducible.
cache="$root/target/local-desktop-release/$commit/$target"
mkdir -p "$cache"
mkdir "$cache/.lock" 2>/dev/null || die "Release cache is locked: $cache/.lock (remove only after the other process exits)"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/rushdino-desktop-release.XXXXXX")
trap 'rm -rf "$tmp" "$cache/.stage-$$"; rmdir "$cache/.lock"' EXIT
mkdir "$tmp/source"
git archive "$commit" | tar -xf - -C "$tmp/source"
source_dir="$tmp/source"
# A clean checkout with the same tree is equivalent to the merged commit and
# permits Cargo to reuse the normal native build caches. Otherwise build the
# archived tree with separate, shared native caches.
if [[ $(git rev-parse 'HEAD^{tree}') == "$(git rev-parse "$commit^{tree}")" && -z $(git status --porcelain --untracked-files=normal) ]]; then
  source_dir="$root"
  server_target="$root/target"
  desktop_target="$root/crates/desktop/target"
else
  server_target="$root/target/local-desktop-release/native-server-target"
  desktop_target="$root/target/local-desktop-release/native-desktop-target"
fi
if [[ -n ${RUSTC_WRAPPER:-} ]] && ! command -v "$RUSTC_WRAPPER" >/dev/null 2>&1; then
  export RUSTC_WRAPPER=
fi
python3 - "$source_dir" "$version" <<'PY'
import pathlib, plistlib, re, sys
p, version = pathlib.Path(sys.argv[1]), sys.argv[2]
def read(path, section):
    text = (p / path).read_text()
    match = re.search(r'(?ms)^\[' + re.escape(section) + r'\]\s*\n(.*?)(?=^\[|\Z)', text)
    v = re.search(r'^version\s*=\s*"([^"]+)"', match.group(1), re.M) if match else None
    return v.group(1) if v else None
versions = [read('Cargo.toml', 'workspace.package'), read('crates/desktop/Cargo.toml', 'package')]
with (p / 'crates/desktop/assets/macos/Info.plist').open('rb') as f:
    versions.append(plistlib.load(f).get('CFBundleShortVersionString'))
if any(v != version for v in versions):
    raise SystemExit(f'Version mismatch: expected {version}, found {versions}')
PY
assets=("$artifact" "$artifact.sha256" "$friendly" "$friendly.sha256")
if [[ $target == *apple-darwin ]]; then assets+=("${artifact%.zip}.dmg" "${artifact%.zip}.dmg.sha256" "${friendly%.zip}.dmg" "${friendly%.zip}.dmg.sha256"); fi
if [[ ! -d "$cache/dist" ]]; then
  # Linux packages retain the server alongside the desktop executable.
  if [[ $target == *linux* ]]; then
    (cd "$source_dir" && unset CARGO_BUILD_TARGET && CARGO_TARGET_DIR="$server_target" cargo build --locked --release -p rushdino-cli)
  fi
  (cd "$source_dir/crates/desktop" && unset CARGO_BUILD_TARGET && CARGO_TARGET_DIR="$desktop_target" cargo build --locked --release)
  if [[ $source_dir == "$root" ]]; then
    [[ $(git rev-parse 'HEAD^{tree}') == "$(git rev-parse "$commit^{tree}")" && -z $(git status --porcelain --untracked-files=normal) ]] || die 'Checkout changed during build'
  fi
  suffix=''; [[ $target == *windows* ]] && suffix=.exe
  server_args=(); [[ $target != *linux* ]] || server_args=(--server-binary "$server_target/release/rushdino$suffix")
  dmg_args=(); [[ $target == *apple-darwin ]] && dmg_args=(--dmg)
  mkdir "$cache/.stage-$$"
  "$source_dir/scripts/package-desktop.sh" --target "$target" --binary "$desktop_target/release/RushDino$suffix" ${server_args[@]+"${server_args[@]}"} ${dmg_args[@]+"${dmg_args[@]}"} --version "$version" --output-dir "$cache/.stage-$$"
  mv "$cache/.stage-$$" "$cache/dist"
fi
for asset in "${assets[@]}"; do [[ -s "$cache/dist/$asset" ]] || die "Missing or empty cached artifact: $asset (remove $cache/dist to rebuild)"; done
cmp -s "$cache/dist/$artifact" "$cache/dist/$friendly" || die "Friendly artifact differs from update artifact"
if [[ $target == *apple-darwin ]]; then
  cmp -s "$cache/dist/${artifact%.zip}.dmg" "$cache/dist/${friendly%.zip}.dmg" || die "Friendly disk image differs from original"
fi
python3 - "$cache/dist" "${assets[@]}" <<'PY'
import hashlib, pathlib, sys
p = pathlib.Path(sys.argv[1])
for name in sys.argv[2:]:
    if name.endswith('.sha256'): continue
    data = (p / name).read_bytes()
    expected = hashlib.sha256(data).hexdigest() + '  ' + name + '\n'
    if (p / (name + '.sha256')).read_text('ascii') != expected:
        raise SystemExit(f'Invalid checksum: {name}')
    print(f'{name}: {len(data)} bytes, sha256:{expected[:64]}')
PY
if [[ $target == *apple-darwin ]]; then
  mkdir "$tmp/unzip"
  ditto -x -k "$cache/dist/$artifact" "$tmp/unzip"
  arch=${target%%-*}; [[ $arch == aarch64 ]] && arch=arm64
  [[ ! -e "$tmp/unzip/RushDino.app/Contents/Resources/rushdino" ]] || die "Cached macOS app includes a server; remove $cache/dist to rebuild"
  lipo "$tmp/unzip/RushDino.app/Contents/MacOS/RushDino" -verify_arch "$arch"
  codesign --verify --strict "$tmp/unzip/RushDino.app/Contents/MacOS/RushDino"
  codesign --verify --strict "$tmp/unzip/RushDino.app"
  hdiutil verify "$cache/dist/${artifact%.zip}.dmg" >/dev/null
elif [[ $target == *linux* ]]; then
  python3 - "$cache/dist/$artifact" <<'PYARCHIVE'
import sys, tarfile
with tarfile.open(sys.argv[1], 'r:gz') as archive:
    for name in ('RushDino', 'rushdino'):
        member = archive.getmember(name)
        if not member.isfile() or member.size == 0 or not member.mode & 0o111:
            raise SystemExit(f'Invalid packaged executable: {name}')
PYARCHIVE
fi
# Always derive metadata from the merged tree, including retries with cached binaries.
metadata=rushdino-compatibility.json
python3 "$root/scripts/release_compatibility.py" "$tag" --source "$tmp/source" > "$tmp/$metadata"
mv "$tmp/$metadata" "$cache/dist/$metadata"
assets+=("$metadata")
# The tag endpoint can return 404 for drafts. Search all release pages before
# deciding to create anything, and use the release ID for subsequent reads.
release_json="$tmp/release.json"
lookup_release() {
  gh api --paginate --slurp "repos/$repo/releases?per_page=100" >"$tmp/releases.json" || die 'Could not list releases (including drafts)'
  python3 - "$tmp/releases.json" "$tag" <<'PYLIST'
import json, sys
pages = json.load(open(sys.argv[1])); tag = sys.argv[2]
matches = [r for page in pages for r in page if r.get('tag_name') == tag]
if len(matches) > 1:
    raise SystemExit('Multiple releases have the requested tag')
if matches:
    print(matches[0]['id'])
PYLIST
}
release_id=$(lookup_release) || die 'Cannot identify release'
if [[ -z $release_id ]]; then
  refs=$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}") || die 'Cannot inspect remote tag'
  [[ -z $refs ]] || die "Tag $tag exists without a release"
  base_notes=$'Download RushDino for your computer:\n\n- Mac with Apple silicon: RushDino-Mac-Apple-Silicon.dmg\n- Mac with Intel: RushDino-Mac-Intel.dmg\n- Windows: RushDino-Windows-x64.exe\n- Linux: RushDino-Linux-x64.tar.gz\n\nZIPs are also available for Mac. Compatibility filenames are retained for automatic updates.'
  changelog_script="$source_dir/scripts/changelog.py"
  if [[ ! -f "$changelog_script" ]]; then
    changelog_script="$root/scripts/changelog.py"
  fi
  changelog_notes=""
  if [[ -f "$source_dir/CHANGELOG.md" && -f "$changelog_script" ]]; then
    changelog_notes="$(python3 "$changelog_script" render "$source_dir/CHANGELOG.md" "$tag" --repo "$repo")"
  fi
  if [[ -n "$changelog_notes" ]]; then
    release_notes="${changelog_notes}"$'\n\n'"## Downloads"$'\n\n'"${base_notes}"
  else
    release_notes="$base_notes"
  fi
  gh release create "$tag" --repo "$repo" --target "$commit" --title "RushDino Desktop $1" --notes "$release_notes" --draft --latest=false
  release_id=$(lookup_release) || die 'Cannot identify newly created draft'
  [[ -n $release_id ]] || die 'New draft not found in release list'
fi
[[ $release_id =~ ^[0-9]+$ ]] || die 'Invalid release ID'
refresh_release() { gh api "repos/$repo/releases/$release_id" >"$release_json" || die 'Cannot inspect release by ID'; }
refresh_release
verify_release() {
  python3 - "$release_json" "$tag" "$commit" <<'PY'
import json, sys
r = json.load(open(sys.argv[1])); tag, commit = sys.argv[2:]
if r.get('tag_name') != tag or r.get('target_commitish') != commit:
    raise SystemExit('Release tag or target commit does not match')
PY
}
verify_release
# The actual tag, when published, must resolve to the exact merged commit.
check_tag() {
  local refs resolved
  refs=$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}") || die 'Cannot verify remote tag'
  resolved=$(printf '%s\n' "$refs" | awk -v peeled="refs/tags/$tag^{}" -v direct="refs/tags/$tag" '$2 == peeled {p=$1} $2 == direct {d=$1} END {print p ? p : d}')
  [[ $resolved == "$commit" ]] || die "Tag $tag does not point to $commit"
}
# Check any existing tag before uploading, including drafts left after interruption.
refs=$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}") || die 'Cannot inspect remote tag'
if [[ -n $refs ]]; then
  check_tag
elif ! python3 - "$release_json" <<'PYDRAFT'
import json, sys
sys.exit(0 if json.load(open(sys.argv[1]))['draft'] else 1)
PYDRAFT
then
  die "Published release has no tag: $tag"
fi
for asset in "${assets[@]}"; do
  if python3 - "$release_json" "$asset" <<'PY'
import json, sys
sys.exit(0 if any(a['name'] == sys.argv[2] for a in json.load(open(sys.argv[1]))['assets']) else 1)
PY
  then
    mkdir -p "$tmp/download"
    gh release download "$tag" --repo "$repo" --pattern "$asset" --dir "$tmp/download" || die "Cannot download $asset"
    cmp -s "$cache/dist/$asset" "$tmp/download/$asset" || die "Published asset differs: $asset"
  else
    gh release upload "$tag" --repo "$repo" "$cache/dist/$asset" || die "Upload failed: $asset"
  fi
  refresh_release
  verify_release
  python3 - "$release_json" "$cache/dist/$asset" <<'PY'
import hashlib, json, pathlib, sys
p = pathlib.Path(sys.argv[2]); data = p.read_bytes()
a = [x for x in json.load(open(sys.argv[1]))['assets'] if x['name'] == p.name]
if len(a) != 1 or a[0]['size'] != len(data) or a[0].get('digest') != 'sha256:' + hashlib.sha256(data).hexdigest():
    raise SystemExit(f'Remote asset size or digest mismatch: {p.name}')
PY
done
if python3 - "$release_json" <<'PY'
import json, sys
sys.exit(0 if json.load(open(sys.argv[1]))['draft'] else 1)
PY
then
  gh release edit "$tag" --repo "$repo" --draft=false --latest=false || die 'Could not publish draft'
else
  check_tag
fi
check_tag
echo "Published $tag at $commit ($target); artifacts retained in $cache/dist"
