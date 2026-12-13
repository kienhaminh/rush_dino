"""Exercise check gate coordination and wrapper handling with disposable stubs."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest


CHECK = Path(__file__).resolve().parents[1] / "check.sh"
REPO = CHECK.parents[1]


class CheckJobs(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.common = self.root / "common"
        self.common.mkdir()
        self.log = self.root / "cargo.log"
        self.stub(
            "git",
            """case "$1 $2" in
  'rev-parse --git-common-dir') echo "$COMMON" ;;
  'rev-parse --path-format=absolute') echo "$COMMON" ;;
  'merge-base HEAD') echo base ;;
  '--version ') echo 'git version 2.44.0' ;;
esac
""",
        )
        self.stub(
            "cargo",
            """echo "$RUN_ID $* jobs=$CARGO_BUILD_JOBS wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
if [[ -n "${BLOCK_FILE:-}" && "$1" == fmt && ! -e "$BLOCK_FILE" ]]; then
  while [[ ! -e "$BLOCK_FILE" ]]; do /bin/sleep 0.05; done
fi
""",
        )
        self.stub("rustc", "exit 0\n")
        self.stub(
            "sccache",
            """if [[ "$1" == --show-stats ]]; then
  printf 'Cache hits 12\\nCache misses 3\\n'
else
  exit "${PROBE_STATUS:-0}"
fi
""",
        )
        self.env = {
            **os.environ,
            "PATH": f"{self.bin}:/usr/bin:/bin",
            "COMMON": str(self.common),
            "LOG": str(self.log),
            "RUSHDINO_CHECK_JOBS": "3",
            "CARGO_BUILD_JOBS": "7",
        }
        for name in (
            "RUSTC_WRAPPER",
            "CARGO_BUILD_RUSTC_WRAPPER",
            "RUSHDINO_CHECK_LOCKED",
        ):
            self.env.pop(name, None)

    def stub(self, name, text):
        path = self.bin / name
        path.write_text("#!/bin/bash\n" + text)
        path.chmod(0o755)

    def checkout(self, name):
        root = self.root / name
        (root / "scripts").mkdir(parents=True)
        (root / "crates" / "desktop").mkdir(parents=True)
        shutil.copy(CHECK, root / "scripts" / "check.sh")
        return root / "scripts" / "check.sh"

    def run_check(self, **env):
        return subprocess.run(
            ["bash", str(self.checkout("checkout"))],
            env={**self.env, **env},
            text=True,
            capture_output=True,
            timeout=15,
        )

    def test_overrides_and_shared_cache_stats(self):
        result = self.run_check(RUN_ID="one")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("jobs=3", result.stdout)
        self.assertIn("jobs=7 wrapper=sccache", self.log.read_text())
        self.assertIn("Cache hits 12 (shared total)", result.stdout)
        self.assertIn("Cache misses 3 (shared total)", result.stdout)

    def test_probe_failure_falls_back_but_explicit_wrapper_is_preserved(self):
        result = self.run_check(RUN_ID="one", PROBE_STATUS="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("sccache unavailable", result.stderr)
        self.assertIn("wrapper=\n", self.log.read_text())
        shutil.rmtree(self.root / "checkout")
        result = self.run_check(RUN_ID="two", PROBE_STATUS="1", RUSTC_WRAPPER="custom")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("wrapper=custom", self.log.read_text())
        self.assertNotIn("sccache unavailable", result.stderr)

    def test_linked_worktrees_serialize_and_release_lock(self):
        first, second = self.checkout("one"), self.checkout("two")
        release = self.root / "release"
        one = subprocess.Popen(
            ["bash", str(first)],
            env={**self.env, "RUN_ID": "one", "BLOCK_FILE": str(release)},
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        self.addCleanup(lambda: one.poll() is None and one.kill())
        deadline = time.monotonic() + 10
        while not self.log.exists() and time.monotonic() < deadline:
            time.sleep(0.02)
        self.assertTrue(self.log.exists(), "first check did not start")
        two = subprocess.Popen(
            ["bash", str(second)],
            env={**self.env, "RUN_ID": "two"},
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        self.addCleanup(lambda: two.poll() is None and two.kill())
        time.sleep(0.3)
        self.assertNotIn("two ", self.log.read_text())
        release.touch()
        self.assertEqual(one.wait(timeout=10), 0)
        self.assertEqual(two.wait(timeout=10), 0)
        self.assertIn("two ", self.log.read_text())

    def test_linked_check_retries_setup_without_copying_cargo_config(self):
        check = self.checkout("linked")
        tree = check.parent.parent
        (tree / ".git").write_text("gitdir: fixture\n")
        (tree / ".rushdino/hooks").mkdir(parents=True)
        (tree / "scripts/worktree").mkdir()
        shutil.copy(REPO / "scripts/worktree/lib.sh", tree / "scripts/worktree/lib.sh")
        shutil.copy(REPO / "scripts/worktree/cargo_cache.py", tree / "scripts/worktree/cargo_cache.py")
        hook = tree / ".rushdino/hooks/worktree-setup"
        shutil.copy(REPO / ".rushdino/hooks/worktree-setup", hook)
        # repo_root resolves the parent of the common Git directory as the main checkout.
        (self.root / ".cargo").mkdir()
        (self.root / ".cargo/config.toml").write_text("[build]\njobs = 42\n")
        build = self.root / "target/debug/build/serde"
        build.mkdir(parents=True)
        (build / "fixture").write_text("cached")
        (self.root / "target/debug/.cargo-build-lock").touch()
        result = subprocess.run(
            ["bash", str(check)], env={**self.env, "RUN_ID": "linked"},
            text=True, capture_output=True, timeout=15,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((tree / ".cargo/config.toml").exists())
        self.assertIn("wrapper=sccache", self.log.read_text())
        if sys.platform == "darwin":
            self.assertEqual((tree / "target/debug/build/serde/fixture").read_text(), "cached")

        (tree / ".cargo").mkdir(exist_ok=True)
        config = tree / ".cargo/config.toml"
        config.write_text("# custom\n")
        result = subprocess.run(
            ["bash", str(check)], env={**self.env, "RUN_ID": "again"},
            text=True, capture_output=True, timeout=15,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(config.read_text(), "# custom\n")


if __name__ == "__main__":
    unittest.main()
