"""Check worktree setup against disposable Cargo layouts."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HOOK = Path(__file__).resolve().parents[2] / ".rushdino/hooks/worktree-setup"


class WorktreeCache(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.main = Path(temp.name) / "main"
        self.tree = Path(temp.name) / "new checkout"
        (self.main / ".cargo").mkdir(parents=True)
        (self.tree / "crates/desktop").mkdir(parents=True)
        (self.main / ".cargo/config.toml").write_text(
            "[profile.dev]\nincremental = false\n"
        )
        (self.main / ".env").write_text("fixture")

    def setup_cache(self):
        return subprocess.run(
            [HOOK],
            cwd=self.tree,
            check=True,
            capture_output=True,
            text=True,
            env={**os.environ, "RUSHDINO_WORKTREE_SOURCE": str(self.main)},
        )

    def test_local_settings_are_preserved_on_reopen(self):
        self.setup_cache()
        config = self.tree / ".cargo/config.toml"
        self.assertEqual(
            config.read_bytes(), (self.main / ".cargo/config.toml").read_bytes()
        )
        self.assertFalse((self.tree / ".env").exists())
        config.write_text("# custom")
        (self.tree / "target").mkdir()
        (self.tree / "target/keep").touch()
        self.setup_cache()
        self.assertEqual(config.read_text(), "# custom")
        self.assertTrue((self.tree / "target/keep").exists())

    @unittest.skipUnless(sys.platform == "darwin", "APFS snapshots")
    def test_clones_only_dependencies_and_skips_busy_targets(self):
        import fcntl

        targets = [Path("target/debug"), Path("crates/desktop/target/debug")]
        for target in targets:
            debug = self.main / target
            for package in ("serde", "rushdino-video"):
                out = debug / "build" / package / "hash/out"
                out.mkdir(parents=True)
                (out / "lib.rlib").write_text("main")
            (debug / ".cargo-build-lock").touch()
            (debug / "rushdino").touch()

        with (self.main / targets[0] / ".cargo-build-lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.setup_cache()
            self.assertFalse((self.tree / "target").exists())
            self.assertTrue((self.tree / targets[1]).exists())

        self.setup_cache()
        for target in targets:
            debug = self.tree / target
            dep = target / "build/serde/hash/out/lib.rlib"
            self.assertEqual((self.tree / dep).read_text(), "main")
            self.assertFalse((debug / "build/rushdino-video").exists())
            self.assertFalse((debug / "rushdino").exists())
            (self.tree / dep).write_text("branch")
            self.assertEqual((self.main / dep).read_text(), "main")
