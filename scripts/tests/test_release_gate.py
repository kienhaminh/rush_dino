"""Release decisions against representative GitHub release and ref responses."""
import importlib.util
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from urllib.error import HTTPError

SCRIPT = Path(__file__).resolve().parents[1] / "release_gate.py"
spec = importlib.util.spec_from_file_location("release_gate", SCRIPT)
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


class Response(io.BytesIO):
    def __init__(self, data):
        super().__init__(json.dumps(data).encode())


class ReleaseGateTests(unittest.TestCase):
    def decide(self, version, releases, ref=None, *, desktop=None, error=None, title=None):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "crates/desktop").mkdir(parents=True)
            (root / "Cargo.toml").write_text(f'[workspace.package]\nversion = "{version}"\n')
            (root / "crates/desktop/Cargo.toml").write_text(f'[package]\nversion = "{desktop or version}"\n')
            output = root / "output"

            def request(req, timeout):
                url = req.full_url
                if error:
                    raise HTTPError(url, error, "error", {}, None)
                if "/releases?" in url:
                    return Response(releases)
                if ref is None:
                    raise HTTPError(url, 404, "not found", {}, None)
                return Response({"object": {"type": "commit", "sha": ref}})

            env = {"GH_TOKEN": "test", "MERGE_SHA": "merge", "GITHUB_REPOSITORY": "owner/repo", "GITHUB_OUTPUT": str(output), "PR_TITLE": title or f"Release v{version}"}
            previous = Path.cwd()
            try:
                os.chdir(root)
                with patch.dict(os.environ, env), patch.object(gate, "urlopen", request):
                    gate.main()
                return output.read_text()
            finally:
                os.chdir(previous)

    def test_ordinary_pr_never_promotes_a_legacy_beta_to_stable(self):
        self.assertIn("publish=false", self.decide("1.2.3", [], title="Fix something"))
        self.assertIn("publish=true", self.decide("1.2.3", [], title="[CRITICAL] Release v1.2.3"))

    def test_beta_title_extends_numeric_cargo_version(self):
        self.assertIn("tag=v1.2.3-beta.1\nversion=1.2.3-beta.1\npublish=true", self.decide("1.2.3", [], title="Release v1.2.3-beta.1"))
        self.assertIn("publish=false", self.decide("1.2.3", [], title="Release v1.2.4-beta.1"))

    def test_new_prerelease_uses_cargo_version(self):
        self.assertEqual(self.decide("1.2.3-rc.1", []), "tag=v1.2.3-rc.1\nversion=1.2.3-rc.1\npublish=true\n")

    def test_published_version_is_skipped_even_after_later_merge(self):
        self.assertIn("publish=false", self.decide("1.2.3", [{"tag_name": "v1.2.3", "draft": False}], "old"))

    def test_matching_draft_can_resume(self):
        draft = [{"tag_name": "v1.2.3", "draft": True, "target_commitish": "merge"}]
        self.assertIn("publish=true", self.decide("1.2.3", draft, "merge"))
        self.assertIn("publish=true", self.decide("1.2.3", draft))

    def test_conflicting_tag_or_draft_never_reused(self):
        with self.assertRaisesRegex(ValueError, "different commit"):
            self.decide("1.2.3", [], "other")
        with self.assertRaisesRegex(ValueError, "different commit"):
            self.decide("1.2.3", [{"tag_name": "v1.2.3", "draft": True, "target_commitish": "other"}])

    def test_registry_error_and_version_mismatch_fail_closed(self):
        with self.assertRaises(HTTPError):
            self.decide("1.2.3", [], error=500)
        with self.assertRaises(ValueError):
            self.decide("1.2.3", [], desktop="1.2.4")


if __name__ == "__main__":
    unittest.main()
