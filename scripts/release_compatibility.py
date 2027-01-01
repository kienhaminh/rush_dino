"""Render a compatibility asset from a verified release checkout or git archive."""
import argparse
import json
from pathlib import Path
import re
import sys


def compatibility(tag: str, source: Path) -> dict:
    match = re.fullmatch(r"(desktop-)?v([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)", tag)
    if not match:
        raise ValueError(f"Invalid release tag: {tag}")
    desktop, version = match.groups()
    path = source / ("crates/desktop/src/client/backend.rs" if desktop else "crates/common/src/constants.rs")
    rust = path.read_text(encoding="utf-8")

    def constant(name):
        values = re.findall(rf"^pub const {name}: u32 = ([0-9]+);", rust, re.MULTILINE)
        if len(values) != 1 or not 0 < int(values[0]) <= 0xFFFFFFFF:
            raise ValueError(f"Expected one positive u32 constant {name} in {path}")
        return int(values[0])

    data = {
        "schema": 1,
        "kind": "desktop" if desktop else "server",
        "version": version,
        "apiVersion": constant("DESKTOP_API_VERSION" if desktop else "API_VERSION"),
        "apiLevel": constant("DESKTOP_API_LEVEL" if desktop else "API_LEVEL"),
    }
    if not desktop:
        data["minClientApiVersion"] = constant("MIN_CLIENT_API_VERSION")
        if data["minClientApiVersion"] > data["apiVersion"]:
            raise ValueError("Minimum client API version exceeds server API version")
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("--source", type=Path, default=Path("."))
    args = parser.parse_args()
    try:
        payload = (json.dumps(compatibility(args.tag, args.source)) + "\n").encode("utf-8")
        if len(payload) >= 4096:
            raise ValueError("Compatibility asset must be smaller than 4 KiB")
    except (ValueError, OSError) as error:
        parser.error(str(error))
    sys.stdout.buffer.write(payload)
