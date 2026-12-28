#!/usr/bin/env python3
"""Promote Unreleased entries and render GitHub release notes from CHANGELOG.md."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
from pathlib import Path
import re
import sys

HEADING_RE = re.compile(r"^##\s+(.+?)\s*$")
UNRELEASED_RE = re.compile(r"^##\s+Unreleased(?:\s|$)")
VERSION_HEADING_RE = re.compile(r"^##\s+(v[^\s]+)(?:\s|$)")


def strip_desktop_prefix(tag: str) -> tuple[str, bool]:
    if tag.startswith("desktop-"):
        return tag[len("desktop-") :], True
    return tag, False


def split_sections(text: str) -> tuple[list[str], list[tuple[str, list[str]]]]:
    """Return preamble lines and list of (heading_line, body_lines) tuples."""
    preamble: list[str] = []
    sections: list[tuple[str, list[str]]] = []
    current_heading: str | None = None
    current_body: list[str] = []

    for line in text.splitlines():
        if HEADING_RE.match(line):
            if current_heading is None:
                preamble = current_body
            else:
                sections.append((current_heading, current_body))
            current_heading = line
            current_body = []
        else:
            current_body.append(line)

    if current_heading is None:
        preamble = current_body
    else:
        sections.append((current_heading, current_body))

    return preamble, sections


def trim_blank_lines(lines: list[str]) -> list[str]:
    start = 0
    end = len(lines)
    while start < end and not lines[start].strip():
        start += 1
    while end > start and not lines[end - 1].strip():
        end -= 1
    return lines[start:end]


def matches_version_heading(heading_line: str, version_tag: str) -> bool:
    pattern = re.compile(rf"^##\s+{re.escape(version_tag)}(?:\s|$)")
    return bool(pattern.match(heading_line))


def promote(changelog_path: Path, tag: str, date_str: str) -> None:
    if not changelog_path.is_file():
        return

    version_tag, _ = strip_desktop_prefix(tag)
    text = changelog_path.read_text(encoding="utf-8")
    preamble, sections = split_sections(text)

    if any(matches_version_heading(heading, version_tag) for heading, _ in sections):
        return

    unreleased_idx = next(
        (i for i, (heading, _) in enumerate(sections) if UNRELEASED_RE.match(heading)),
        None,
    )
    if unreleased_idx is None:
        return

    unreleased_heading, unreleased_body = sections[unreleased_idx]
    entries = trim_blank_lines(unreleased_body)
    if not entries:
        return

    new_sections: list[tuple[str, list[str]]] = []
    for i, section in enumerate(sections):
        if i == unreleased_idx:
            new_sections.append((unreleased_heading, [""]))
            new_sections.append((f"## {version_tag} ({date_str})", ["", *entries, ""]))
        else:
            new_sections.append(section)

    out_lines = list(preamble)
    for heading, body in new_sections:
        out_lines.append(heading)
        out_lines.extend(body)

    changelog_path.write_text("\n".join(out_lines).rstrip("\n") + "\n", encoding="utf-8")


def render(changelog_path: Path, tag: str, repo: str | None, prev_tag: str | None) -> str:
    if not changelog_path.is_file():
        return ""

    version_tag, is_desktop = strip_desktop_prefix(tag)
    text = changelog_path.read_text(encoding="utf-8")
    _, sections = split_sections(text)

    match_idx = next(
        (
            i
            for i, (heading, _) in enumerate(sections)
            if matches_version_heading(heading, version_tag)
        ),
        None,
    )
    if match_idx is None:
        return ""

    entries = trim_blank_lines(sections[match_idx][1])
    if not entries:
        return ""

    resolved_prev = prev_tag or ""
    if not resolved_prev:
        for heading, _ in sections[match_idx + 1 :]:
            m = VERSION_HEADING_RE.match(heading)
            if m:
                prev_version = m.group(1)
                resolved_prev = f"desktop-{prev_version}" if is_desktop else prev_version
                break

    parts = ["## What's Changed", "\n".join(entries)]
    if repo and resolved_prev:
        parts.append("")
        parts.append(f"**Full Changelog**: https://github.com/{repo}/compare/{resolved_prev}...{tag}")

    return "\n".join(parts) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    promote_p = subparsers.add_parser("promote", help="Promote ## Unreleased entries to a release heading.")
    promote_p.add_argument("changelog_path", type=Path)
    promote_p.add_argument("tag")
    promote_p.add_argument("--date", default=datetime.now(timezone.utc).date().isoformat())

    render_p = subparsers.add_parser("render", help="Render GitHub release notes for a tag.")
    render_p.add_argument("changelog_path", type=Path)
    render_p.add_argument("tag")
    render_p.add_argument("--repo", default="")
    render_p.add_argument("--prev-tag", default="")

    args = parser.parse_args(argv)
    if args.command == "promote":
        promote(args.changelog_path, args.tag, args.date)
        return 0
    if args.command == "render":
        output = render(
            args.changelog_path,
            args.tag,
            args.repo or None,
            args.prev_tag or None,
        )
        if output:
            sys.stdout.write(output)
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
