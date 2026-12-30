#!/usr/bin/env bash
# CI retries can encounter a release already published locally. Never replace
# its compatibility declaration, even when replacing CLI binaries.
set -euo pipefail
tag=$1
asset=rushdino-compatibility.json
published=$(gh release view "$tag" --json assets --jq '.assets[].name')
if grep -qxF "$asset" <<<"$published"; then
  gh release download "$tag" --pattern "$asset" --output - | cmp "$asset" -
else
  gh release upload "$tag" "$asset"
fi
