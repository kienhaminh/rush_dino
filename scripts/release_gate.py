#!/usr/bin/env python3
"""Decide whether a merged commit may create or resume its versioned release."""
import json
import os
from pathlib import Path
import re
import sys
import tomllib
from urllib.error import HTTPError
from urllib.request import Request, urlopen


def main():
    with open("Cargo.toml", "rb") as file:
        version = tomllib.load(file)["workspace"]["package"]["version"]
    with open("crates/desktop/Cargo.toml", "rb") as file:
        desktop_version = tomllib.load(file)["package"]["version"]
    if version != desktop_version or not re.fullmatch(
        r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?", version
    ):
        raise ValueError("workspace and desktop versions must match a numeric release version")
    title = os.environ["PR_TITLE"]
    suffix = r"(?:-beta\.(?:0|[1-9][0-9]*))?" if "-" not in version else ""
    match = re.fullmatch(r"(?:\[CRITICAL\] )?Release (v" + re.escape(version) + suffix + r")", title)
    if match is None:
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as file:
            print(f"tag=v{version}\nversion={version}\npublish=false", file=file)
        print(f"v{version}: ordinary merged PR; skip")
        return
    tag = match.group(1)
    version = tag[1:]
    sha = os.environ["MERGE_SHA"]
    base = f'https://api.github.com/repos/{os.environ["GITHUB_REPOSITORY"]}'

    def get(path, allow_missing=False):
        request = Request(base + path, headers={
            "Authorization": "Bearer " + os.environ["GH_TOKEN"],
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
        })
        try:
            with urlopen(request, timeout=30) as response:
                return json.load(response)
        except HTTPError as error:
            error.close()
            if allow_missing and error.code == 404:
                return None
            raise

    # The list endpoint includes drafts visible to this token; paginate old history.
    page = 1
    release = None
    while True:
        releases = get(f"/releases?per_page=100&page={page}")
        release = next((item for item in releases if item["tag_name"] == tag), None)
        if release is not None or len(releases) < 100:
            break
        page += 1
    if release is not None and not release["draft"]:
        publish = False
    else:
        ref = get(f"/git/ref/tags/{tag}", allow_missing=True)
        obj = ref["object"] if ref else None
        while obj and obj["type"] == "tag":
            obj = get(f'/git/tags/{obj["sha"]}')["object"]
        if obj and (obj["type"] != "commit" or obj["sha"] != sha):
            raise ValueError(f"{tag} already points to a different commit")
        if release is not None and obj is None and release["target_commitish"] != sha:
            raise ValueError(f"draft {tag} targets a different commit")
        publish = True
    output = Path(os.environ["GITHUB_OUTPUT"])
    with output.open("a", encoding="utf-8") as file:
        print(f"tag={tag}\nversion={version}\npublish={str(publish).lower()}", file=file)
    print(f"{tag}: {'build release' if publish else 'already published; skip'}")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, ValueError, OSError, HTTPError) as error:
        print(f"Release gate failed: {error}", file=sys.stderr)
        sys.exit(1)
