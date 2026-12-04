#!/usr/bin/env python3
"""Static architecture, migration, design-system, and docs integrity linter."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

EXPECTED_LEGACY_MANIFEST_SHA256 = (
    "ab3615f712a01a89ab3f3b915c99b8a730e94e9d5df857259115b12c89fc8a55"
)

PREEXISTING_NO_COMMENT_MIGRATIONS = frozenset(
    {
        "20261201120000_unrestrict_default_bot_tools.sql",
        "20261202120000_derived_records_fts.sql",
        "20261202150000_file_read_state.sql",
    }
)

RAW_COLOR_ALLOWLIST = frozenset(
    {
        "crates/desktop/src/theme.rs",
        "crates/desktop/src/theme_tests.rs",
        "crates/desktop/src/views/chat/avatar.rs",
        "crates/desktop/src/views/spaces/build/panel.rs",
        "crates/desktop/src/views/spaces/design/inspector.rs",
    }
)

GRADIENT_ALLOWLIST = frozenset(
    {
        "crates/desktop/src/views/chat/transcript.rs",
    }
)

BOX_SHADOW_ALLOWLIST = frozenset(
    {
        "crates/desktop/src/theme.rs",
        "crates/desktop/src/views/board/mod.rs",
        "crates/desktop/src/shell/rail.rs",
    }
)

PRIMARY_BUTTON_MULTI_ALLOWLIST = frozenset(
    {
        "crates/desktop/src/views/settings/components.rs",
        "crates/desktop/src/views/spaces/mod.rs",
    }
)

MIGRATION_FILENAME_RE = re.compile(r"^\d{14}_[a-z0-9_]+\.sql$")
CROSS_ROUTE_RE = re.compile(r"\bcrate::routes::([a-zA-Z0-9_]+)::")
FORBIDDEN_WEIGHT_RE = re.compile(
    r"\bFontWeight::(?:BOLD|EXTRA_BOLD|BLACK)\b|\.font_bold\s*\("
)
RAW_COLOR_RE = re.compile(r"(?<![a-zA-Z0-9_])(?:rgb|rgba|hsla)\s*\(")
SHADOW_HELPER_RE = re.compile(r"\.shadow_(?:2xs|xs|sm|md|lg|xl)\s*\(")
BOX_SHADOW_CTOR_RE = re.compile(r"\bBoxShadow\s*(?:::new\s*\(|\{)")
GENERIC_LABEL_RE = re.compile(r"""\.label\(\s*"(?:OK|Ok|Submit)"\s*\)""")
PRIMARY_BUTTON_CALL_RE = re.compile(r"\bprimary_button\s*\(")
BEGIN_SQL_RE = re.compile(
    r"""sqlx::query(?:_with)?\s*\(\s*["']\s*BEGIN(?:\s+(?:DEFERRED|TRANSACTION))?\s*["']"""
)
CODE_FENCE_RE = re.compile(r"```.*?```", re.DOTALL)
INLINE_CODE_RE = re.compile(r"`[^`\n]+`")
MD_LINK_RE = re.compile(r"\[[^\]]+\]\(([^)]+)\)")
CODE_PATH_RE = re.compile(r"`((?:crates|scripts|spaces)/[^`\s]+)`")


def _tracked_files(root: Path) -> set[str] | None:
    if not (root / ".git").exists():
        return None
    proc = subprocess.run(
        ["git", "ls-files"],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        return None
    return {line.strip() for line in proc.stdout.splitlines() if line.strip()}


def _iter_files(root: Path, rel_dir: str, suffix: str) -> list[Path]:
    base = root / rel_dir
    if not base.exists():
        return []
    out: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = [
            d
            for d in sorted(dirnames)
            if d not in {"target", "node_modules", ".git", "dist", ".scratch"}
        ]
        for name in sorted(filenames):
            if name.endswith(suffix):
                out.append(Path(dirpath) / name)
    return out


def _toml_sections(text: str) -> dict[str, list[str]]:
    sections: dict[str, list[str]] = {"": []}
    current = ""
    for raw_line in text.splitlines():
        line = raw_line.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            current = line[1:-1].strip()
            sections.setdefault(current, [])
        else:
            sections.setdefault(current, []).append(line)
    return sections


def _check_crate_dependencies(root: Path, errors: list[str]) -> None:
    sec_toml = root / "crates/security/Cargo.toml"
    if sec_toml.exists():
        deps = "\n".join(_toml_sections(sec_toml.read_text()).get("dependencies", []))
        if re.search(r"(?m)^rushdino-common\b", deps):
            errors.append(
                "crates/security/Cargo.toml: [dependencies] must not depend on rushdino-common"
            )

    prov_toml = root / "crates/providers/Cargo.toml"
    if prov_toml.exists():
        deps = "\n".join(_toml_sections(prov_toml.read_text()).get("dependencies", []))
        if re.search(r"(?m)^rushdino-auth\b", deps):
            errors.append(
                "crates/providers/Cargo.toml: [dependencies] must not depend on rushdino-auth"
            )

    crates_dir = root / "crates"
    if crates_dir.exists():
        for toml_path in sorted(crates_dir.glob("*/Cargo.toml")):
            rel = toml_path.relative_to(root).as_posix()
            sections = _toml_sections(toml_path.read_text())
            deps = "\n".join(sections.get("dependencies", []))
            if "test-support" in deps:
                errors.append(
                    f"{rel}: [dependencies] must not enable test-support"
                )
            for line in sections.get("features", []):
                if re.match(r"^default\s*=", line) and "test-support" in line:
                    errors.append(
                        f"{rel}: default features must not enable test-support"
                    )


def _check_adapter_boundaries(root: Path, errors: list[str]) -> None:
    for path in _iter_files(root, "crates/server/src/routes", ".rs"):
        rel = path.relative_to(root).as_posix()
        if rel.endswith("_tests.rs"):
            continue
        text = path.read_text()
        if "sqlx::query" in text:
            errors.append(f"{rel}: route adapter must not contain sqlx::query")
        for match in CROSS_ROUTE_RE.finditer(text):
            target = match.group(1)
            if target != "common":
                errors.append(
                    f"{rel}: route adapter must not call crate::routes::{target}"
                )

    for path in _iter_files(root, "crates/cli/src/commands", ".rs"):
        rel = path.relative_to(root).as_posix()
        if rel.endswith("_tests.rs"):
            continue
        if "sqlx::query" in path.read_text():
            errors.append(f"{rel}: CLI command adapter must not contain sqlx::query")


def _check_sqlite_and_migrations(
    root: Path, expected_legacy_hash: str, errors: list[str]
) -> None:
    mig_dir = root / "crates/common/migrations"
    if mig_dir.exists():
        for sql_path in sorted(mig_dir.glob("*.sql")):
            name = sql_path.name
            rel = sql_path.relative_to(root).as_posix()
            if not MIGRATION_FILENAME_RE.match(name):
                errors.append(
                    f"{rel}: migration filename must match YYYYMMDDHHMMSS_description.sql"
                )
            raw = sql_path.read_bytes()
            if b"\r" in raw:
                errors.append(f"{rel}: migration must use LF line endings only")
            text = raw.decode("utf-8", errors="replace").lstrip()
            if (
                name not in PREEXISTING_NO_COMMENT_MIGRATIONS
                and not text.startswith("--")
            ):
                errors.append(
                    f"{rel}: new migrations must start with a '--' contract comment"
                )

    legacy_dir = root / "crates/common/migrations_legacy"
    if legacy_dir.exists():
        items = []
        for p in sorted(legacy_dir.glob("*.sql")):
            h = hashlib.sha256(p.read_bytes()).hexdigest()
            items.append(f"{p.name}:{h}")
        actual_hash = hashlib.sha256("\n".join(items).encode()).hexdigest()
        if actual_hash != expected_legacy_hash:
            errors.append(
                "crates/common/migrations_legacy: frozen legacy migrations were modified "
                f"(expected {expected_legacy_hash}, got {actual_hash})"
            )

    for path in _iter_files(root, "crates", ".rs"):
        rel = path.relative_to(root).as_posix()
        text = path.read_text(errors="ignore")
        if "sqlx::query!" in text:
            errors.append(
                f"{rel}: use runtime sqlx::query(...) instead of sqlx::query!"
            )
        if rel != "crates/space/src/ledger.rs" and BEGIN_SQL_RE.search(text):
            errors.append(
                f"{rel}: write transactions must open with BEGIN IMMEDIATE, not bare BEGIN"
            )


def _check_desktop_design(root: Path, errors: list[str]) -> None:
    for path in _iter_files(root, "crates/desktop/src", ".rs"):
        rel = path.relative_to(root).as_posix()
        text = path.read_text(errors="ignore")
        if FORBIDDEN_WEIGHT_RE.search(text):
            errors.append(
                f"{rel}: FontWeight::BOLD/EXTRA_BOLD/BLACK and .font_bold() are disallowed"
            )
        if rel not in GRADIENT_ALLOWLIST and (
            "linear_gradient" in text or "LinearGradient" in text
        ):
            errors.append(
                f"{rel}: gradients are disallowed outside chat floating header fade"
            )
        if rel not in RAW_COLOR_ALLOWLIST and RAW_COLOR_RE.search(text):
            errors.append(
                f"{rel}: raw rgb()/rgba()/hsla() colors are disallowed outside theme.rs"
            )
        if SHADOW_HELPER_RE.search(text):
            errors.append(
                f"{rel}: resting .shadow_* helpers are disallowed; use theme shadow tokens"
            )
        if rel not in BOX_SHADOW_ALLOWLIST and BOX_SHADOW_CTOR_RE.search(text):
            errors.append(
                f"{rel}: BoxShadow literals are disallowed outside theme.rs"
            )
        if not rel.endswith("_tests.rs") and GENERIC_LABEL_RE.search(text):
            errors.append(
                f"{rel}: generic button labels ('OK'/'Submit') are disallowed; use verb-first labels"
            )
        if (
            rel.startswith("crates/desktop/src/views/")
            and not rel.endswith("_tests.rs")
            and rel not in PRIMARY_BUTTON_MULTI_ALLOWLIST
            and len(PRIMARY_BUTTON_CALL_RE.findall(text)) > 1
        ):
            errors.append(
                f"{rel}: at most one primary_button() call per view file"
            )


def _check_test_and_config_hygiene(
    root: Path, tracked: set[str] | None, errors: list[str]
) -> None:
    config_candidates = [
        ".cargo/config.toml",
        "Cargo.toml",
    ]
    config_candidates.extend(
        p.relative_to(root).as_posix() for p in sorted((root / "crates").glob("*/Cargo.toml"))
        if (root / "crates").exists()
    )
    config_candidates.extend(
        p.relative_to(root).as_posix()
        for p in sorted((root / ".github/workflows").glob("*.yml"))
        if (root / ".github/workflows").exists()
    )
    for rel in config_candidates:
        if rel == ".cargo/config.toml" and tracked is not None and rel not in tracked:
            continue
        p = root / rel
        if p.exists() and "RUST_TEST_THREADS" in p.read_text(errors="ignore"):
            errors.append(
                f"{rel}: RUST_TEST_THREADS must remain machine-local, never tracked"
            )

    for path in _iter_files(root, "crates", ".rs"):
        rel = path.relative_to(root).as_posix()
        is_test = rel.endswith("_tests.rs") or "/tests/" in rel
        if not is_test or rel == "crates/agent/src/tools/bash_tests.rs":
            continue
        for idx, line in enumerate(path.read_text(errors="ignore").splitlines(), 1):
            if "~/.rushdino" in line and "never ~/.rushdino" not in line:
                stripped = line.lstrip()
                if not stripped.startswith("//"):
                    errors.append(
                        f"{rel}:{idx}: tests must use disposable RUSHDINO_HOME, never ~/.rushdino"
                    )


def _expand_braces(pattern: str) -> list[str]:
    match = re.search(r"\{([^{}]+)\}", pattern)
    if not match:
        return [pattern]
    prefix = pattern[: match.start()]
    suffix = pattern[match.end() :]
    out: list[str] = []
    for part in match.group(1).split(","):
        out.extend(_expand_braces(prefix + part.strip() + suffix))
    return out


def _check_docs_integrity(root: Path, errors: list[str]) -> None:
    docs_json = root / "docs/docs.json"
    if docs_json.exists():
        cfg = json.loads(docs_json.read_text())
        for group in cfg.get("navigation", {}).get("groups", []):
            for page in group.get("pages", []):
                target = root / "docs" / f"{page}.md"
                if not target.exists():
                    errors.append(
                        f"docs/docs.json: referenced page docs/{page}.md is missing"
                    )

    md_files: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [
            d
            for d in sorted(dirnames)
            if d
            not in {
                "target",
                "node_modules",
                ".git",
                "dist",
                ".scratch",
                ".rushdino",
                ".impeccable",
            }
        ]
        for name in sorted(filenames):
            if name.endswith(".md"):
                p = Path(dirpath) / name
                rel = p.relative_to(root).as_posix()
                if rel.startswith(("crates/common/src/skills/", "spaces/")):
                    continue
                md_files.append(p)

    for md_path in md_files:
        rel = md_path.relative_to(root).as_posix()
        text = CODE_FENCE_RE.sub("", md_path.read_text(errors="ignore"))
        text = INLINE_CODE_RE.sub("", text)
        for match in MD_LINK_RE.finditer(text):
            target = match.group(1).strip()
            if target.startswith(("http://", "https://", "mailto:", "#")):
                continue
            path_part = target.split("#", 1)[0]
            if not path_part:
                continue
            if path_part.startswith("/"):
                cand = root / "docs" / path_part.lstrip("/")
                ok = cand.exists() or (cand.with_suffix(".md")).exists()
            else:
                cand = (md_path.parent / path_part).resolve()
                ok = cand.exists()
            if not ok:
                errors.append(f"{rel}: broken markdown link '{target}'")

    features_dir = root / "docs/features"
    if features_dir.exists():
        for feature_md in sorted(features_dir.glob("*.md")):
            rel = feature_md.relative_to(root).as_posix()
            text = feature_md.read_text(errors="ignore")
            m = re.search(r"^## Code\b.*$", text, re.MULTILINE | re.DOTALL)
            if not m:
                continue
            section = text[m.start() :]
            for match in CODE_PATH_RE.finditer(section):
                for expanded in _expand_braces(match.group(1)):
                    if not (root / expanded).exists():
                        errors.append(
                            f"{rel}: ## Code references missing path '{expanded}'"
                        )


def lint_repo(
    root: Path, expected_legacy_hash: str = EXPECTED_LEGACY_MANIFEST_SHA256
) -> list[str]:
    errors: list[str] = []
    tracked = _tracked_files(root)
    _check_crate_dependencies(root, errors)
    _check_adapter_boundaries(root, errors)
    _check_sqlite_and_migrations(root, expected_legacy_hash, errors)
    _check_desktop_design(root, errors)
    _check_test_and_config_hygiene(root, tracked, errors)
    _check_docs_integrity(root, errors)
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parents[1],
        help="Repository root to lint",
    )
    args = parser.parse_args()
    errors = lint_repo(args.root.resolve())
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        print(f"Found {len(errors)} repo rule violation(s).", file=sys.stderr)
        return 1
    print("All repo rules checks passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
