"""Unit tests for scripts/changelog.py."""

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "changelog.py"
_SPEC = importlib.util.spec_from_file_location("rushdino_changelog", SCRIPT)
assert _SPEC and _SPEC.loader
_CHANGELOG = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(_CHANGELOG)


def run_changelog(*args: str) -> SimpleNamespace:
    stdout = io.StringIO()
    stderr = io.StringIO()
    with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
        returncode = _CHANGELOG.main(list(args))
    return SimpleNamespace(returncode=returncode, stdout=stdout.getvalue(), stderr=stderr.getvalue())


class ChangelogScriptTests(unittest.TestCase):
    def test_promote_moves_unreleased_entries_to_release_heading(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "CHANGELOG.md"
            path.write_text(
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "* Desktop: fix message flicker (#562)\n"
                "* CLI: support --json output\n\n"
                "## v0.1.10 (2026-12-26)\n\n"
                "* Desktop: glass buttons (#559)\n",
                encoding="utf-8",
            )
            res = run_changelog("promote", str(path), "v0.1.11", "--date", "2026-12-27")
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(
                path.read_text(encoding="utf-8"),
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "## v0.1.11 (2026-12-27)\n\n"
                "* Desktop: fix message flicker (#562)\n"
                "* CLI: support --json output\n\n"
                "## v0.1.10 (2026-12-26)\n\n"
                "* Desktop: glass buttons (#559)\n",
            )

    def test_promote_is_noop_when_unreleased_empty_or_tag_exists(self):
        with tempfile.TemporaryDirectory() as tmp:
            empty_path = Path(tmp) / "empty.md"
            empty_text = (
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "## v0.1.10 (2026-12-26)\n\n"
                "* Desktop: glass buttons (#559)\n"
            )
            empty_path.write_text(empty_text, encoding="utf-8")
            res = run_changelog("promote", str(empty_path), "v0.1.11", "--date", "2026-12-27")
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(empty_path.read_text(encoding="utf-8"), empty_text)

            existing_path = Path(tmp) / "existing.md"
            existing_text = (
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "* New unreleased item\n\n"
                "## v0.1.10 (2026-12-26)\n\n"
                "* Desktop: glass buttons (#559)\n"
            )
            existing_path.write_text(existing_text, encoding="utf-8")
            res2 = run_changelog(
                "promote", str(existing_path), "desktop-v0.1.10", "--date", "2026-12-27"
            )
            self.assertEqual(res2.returncode, 0, res2.stderr)
            self.assertEqual(existing_path.read_text(encoding="utf-8"), existing_text)

    def test_render_cli_and_desktop_tags_with_compare_link(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "CHANGELOG.md"
            path.write_text(
                "# Changelog\n\n"
                "## Unreleased\n\n"
                "## v0.1.11 (2026-12-27)\n\n"
                "* Desktop: fix message flicker (#562)\n"
                "* CLI: support --json output\n\n"
                "## v0.1.10 (2026-12-26)\n\n"
                "* Desktop: glass buttons (#559)\n",
                encoding="utf-8",
            )
            cli_res = run_changelog("render", str(path), "v0.1.11", "--repo", "owner/repo")
            self.assertEqual(cli_res.returncode, 0, cli_res.stderr)
            self.assertEqual(
                cli_res.stdout,
                "## What's Changed\n"
                "* Desktop: fix message flicker (#562)\n"
                "* CLI: support --json output\n\n"
                "**Full Changelog**: https://github.com/owner/repo/compare/v0.1.10...v0.1.11\n",
            )

            desktop_res = run_changelog(
                "render", str(path), "desktop-v0.1.11", "--repo", "owner/repo"
            )
            self.assertEqual(desktop_res.returncode, 0, desktop_res.stderr)
            self.assertEqual(
                desktop_res.stdout,
                "## What's Changed\n"
                "* Desktop: fix message flicker (#562)\n"
                "* CLI: support --json output\n\n"
                "**Full Changelog**: https://github.com/owner/repo/compare/desktop-v0.1.10...desktop-v0.1.11\n",
            )

            # Without a prior section, omit the compare link.
            oldest_res = run_changelog("render", str(path), "v0.1.10", "--repo", "owner/repo")
            self.assertEqual(oldest_res.returncode, 0, oldest_res.stderr)
            self.assertEqual(
                oldest_res.stdout,
                "## What's Changed\n* Desktop: glass buttons (#559)\n",
            )

    def test_render_returns_empty_for_missing_file_or_version(self):
        with tempfile.TemporaryDirectory() as tmp:
            missing = Path(tmp) / "missing.md"
            res = run_changelog("render", str(missing), "v0.1.10", "--repo", "owner/repo")
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertEqual(res.stdout, "")

            path = Path(tmp) / "CHANGELOG.md"
            path.write_text("# Changelog\n\n## Unreleased\n\n* Pending\n", encoding="utf-8")
            res2 = run_changelog("render", str(path), "v0.1.10", "--repo", "owner/repo")
            self.assertEqual(res2.returncode, 0, res2.stderr)
            self.assertEqual(res2.stdout, "")


if __name__ == "__main__":
    unittest.main()
