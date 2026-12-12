"""Regression tests for workspace isolation in the nightly dead-code report."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import deadcode
sys.path.pop(0)


class WorkspaceScan(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.desktop = self.root / "crates/desktop"
        self.video = self.root / "crates/video/src/lib.rs"
        self.server = self.root / "crates/server/src/lib.rs"
        self.ui = self.desktop / "src/lib.rs"
        for path in (self.video, self.server, self.ui):
            path.parent.mkdir(parents=True)
            path.write_text("pub fn run() {}\n")
        (self.desktop / "Cargo.toml").write_text("[workspace]\n")
        for args in (["init", "-q"], ["add", "crates"]):
            subprocess.run(["git", *args], cwd=self.root, check=True)
        patch = mock.patch.object(deadcode, "ROOT", self.root)
        patch.start()
        self.addCleanup(patch.stop)

    def test_desktop_dep_info_uses_its_own_relative_paths(self):
        for workspace, inputs in [(self.root, "crates/server/src/lib.rs"), (self.desktop, "src/lib.rs")]:
            target = workspace / "target/debug"
            target.mkdir(parents=True)
            (target / "app.d").write_text(f"app: {inputs}\n")
        self.assertEqual(deadcode.orphan_files(), ["crates/video/src/lib.rs"])

    def test_cache_invalidates_only_affected_workspaces_and_shared_dependencies(self):
        def keys():
            return tuple(deadcode.index_key(w) for w in deadcode.workspaces())

        # Stub tool versions while retaining git's actual view of the fixture.
        with mock.patch.object(deadcode, "subprocess", wraps=subprocess) as runner:
            runner.run.return_value = subprocess.CompletedProcess([], 0, stdout=b"demo")
            a, b = keys()
            self.ui.write_text("pub fn new_ui() {}\n")
            c, d = keys()
            self.assertEqual(a, c)
            self.assertNotEqual(b, d)
            self.server.write_text("pub fn new_api() {}\n")
            e, f = keys()
            self.assertNotEqual(c, e)
            self.assertEqual(d, f)
            self.video.write_text("pub fn shared() {}\n")
            g, h = keys()
            self.assertNotEqual(g, e)
            self.assertNotEqual(h, f)

    def test_semantic_cache_keeps_cross_workspace_references_and_rechecks_on_change(self):
        def collect(workspace, _index, _tracked, definitions, used):
            if workspace == self.root:
                definitions["video/run"] = ("crates/video/src/lib.rs", 1, "fn", "run")
            else:
                definitions["ui/run"] = ("crates/desktop/src/lib.rs", 1, "fn", "run")
                used.add("video/run")

        def invoke(command, **_kwargs):
            Path(command[4]).touch()
            return subprocess.CompletedProcess(command, 0, stderr="")

        files = deadcode.git_files("crates/*.rs")
        with mock.patch.object(deadcode, "git_files", return_value=files), mock.patch.dict(os.environ), \
                mock.patch.object(deadcode, "index_key", return_value="one"), \
                mock.patch.object(deadcode, "collect_symbols", side_effect=collect), \
                mock.patch.object(deadcode, "subprocess", wraps=subprocess) as runner:
            os.environ.pop("RUST_ANALYZER", None)
            runner.run.side_effect = invoke
            expected = ["crates/desktop/src/lib.rs:1 fn run"]
            self.assertEqual(deadcode.semantic_unused_exports(), expected)
            self.assertEqual(deadcode.semantic_unused_exports(), expected)
            self.assertEqual(runner.run.call_count, 2)
            with mock.patch.object(deadcode, "FRESH", True):
                self.assertEqual(deadcode.semantic_unused_exports(), expected)
            self.assertEqual(runner.run.call_count, 4)
