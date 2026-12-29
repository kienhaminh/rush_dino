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
  'rev-parse --show-toplevel') pwd ;;
  'rev-parse --git-common-dir') echo "$COMMON" ;;
  'rev-parse --path-format=absolute') echo "$COMMON" ;;
  'merge-base HEAD') echo base ;;
  'diff --name-only') echo "$CHANGED" ;;
  '--version ') echo 'git version 2.44.0' ;;
esac
""",
        )
        self.stub(
            "cargo",
            """echo "$RUN_ID $* jobs=$CARGO_BUILD_JOBS wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
if [[ "$1" == "${FAIL_STEP:-}" ]]; then exit 1; fi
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
            "RUSHDINO_ARTIFACT_LEASE",
            "PRUNE_STALE_DAYS",
        ):
            self.env.pop(name, None)

    def stub(self, name, text):
        path = self.bin / name
        path.write_text("#!/bin/bash\n" + text)
        path.chmod(0o755)

    def checkout(self, name):
        root = self.root / name
        (root / "scripts").mkdir(parents=True)
        for crate in ("agent", "common", "providers", "server", "desktop"):
            manifest = root / "crates" / crate / "Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text(f'[package]\nname = "rushdino-{crate}"\n')
        shutil.copy(CHECK, root / "scripts" / "check.sh")
        shutil.copy(CHECK.with_name("prune-target.sh"), root / "scripts")
        (root / "scripts/prune_cargo.py").write_text(
            'import sys\nwith open("pruned", "a") as log: print(*sys.argv[1:], file=log)\n'
        )
        shutil.copy(CHECK.with_name("clippy.sh"), root / "scripts" / "clippy.sh")
        return root / "scripts" / "check.sh"

    def run_check(self, *args, **env):
        return subprocess.run(
            ["bash", str(self.checkout("checkout")), *args],
            env={**self.env, **env},
            text=True,
            capture_output=True,
            timeout=15,
        )

    def assert_clippy_policy(self, count):
        commands = [line for line in self.log.read_text().splitlines() if "clippy " in line]
        self.assertEqual(len(commands), count)
        for command in commands:
            flags = command.split(" -- ", 1)[1].split()
            denied = {name for flag, name in zip(flags, flags[1:]) if flag == "-D"}
            self.assertTrue({
                "warnings", "unsafe_op_in_unsafe_fn", "clippy::undocumented_unsafe_blocks",
                "clippy::panic_in_result_fn", "clippy::dbg_macro", "clippy::todo",
            } <= denied, command)
            self.assertNotIn("clippy::unwrap_used", denied)

    def test_workspace_and_desktop_enforce_the_same_clippy_policy(self):
        result = self.run_check(CHANGED="crates/desktop/src/main.rs")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_clippy_policy(2)

    def test_wrapped_check_reuses_lease_and_prunes_once(self):
        check = self.checkout("wrapped")
        result = subprocess.run(
            ["bash", str(check.with_name("prune-target.sh")), "run", "bash", str(check)],
            cwd=check.parents[1], env=self.env, capture_output=True, text=True, timeout=15,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((check.parents[1] / "pruned").read_text(), "3 auto\n")

    def test_focus_server_builds_cli_before_filtered_nextest(self):
        self.stub("cargo-nextest", "exit 0")
        result = self.run_check("focus", "server", "group_chat", RUN_ID="focus", RUSHDINO_NO_NEXTEST="")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "checkout/pruned").read_text(), "3 auto\n")
        lines = self.log.read_text().splitlines()
        self.assertEqual([line.split()[1] for line in lines], ["fmt", "clippy", "build", "nextest"])
        self.assertIn("-p rushdino-server group_chat", lines[-1])
        self.assertIn("-p rushdino-cli --bin rushdino", lines[-2])
        self.assert_clippy_policy(1)

    def test_focus_desktop_stops_on_lint_failure(self):
        result = self.run_check("focus", "desktop", FAIL_STEP="clippy")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("clippy", self.log.read_text())
        self.assertNotIn("test ", self.log.read_text())
        self.assertFalse((self.root / "checkout/pruned").exists())
        self.assert_clippy_policy(1)

    def test_focus_filter_with_cargo_test(self):
        result = self.run_check("focus", "server", "--lib", "migration", RUSHDINO_NO_NEXTEST="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        log = self.log.read_text()
        self.assertNotIn("build ", log)
        self.assertIn("clippy --locked --lib", log)
        self.assertIn("-p rushdino-server --lib migration -- --test-threads=3", log)

    def test_catalog_changes_check_consumers_once(self):
        result = self.run_check(CHANGED="crates/catalog/tools/read.yaml\ncrates/agent/src/lib.rs")
        self.assertEqual(result.returncode, 0, result.stderr)
        log = self.log.read_text()
        self.assertEqual(log.count("-p rushdino-agent"), 1)
        self.assertEqual(log.count("-p rushdino-providers"), 1)
        self.assertEqual(log.count("-p rushdino-common"), 1)
        self.assertEqual(log.count("-p rushdino-server"), 1)

    def test_default_runs_repo_rules_once(self):
        result = self.run_check(CHANGED="crates/common/src/lib.rs")
        self.assertEqual(result.returncode, 0, result.stderr)
        log = self.log.read_text()
        self.assertNotIn("--test repo_rules", log)
        self.assertIn("-p rushdino-common --", log)

    def test_overrides_and_shared_cache_stats(self):
        result = self.run_check(RUN_ID="one")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("--test repo_rules", self.log.read_text())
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

    def test_cancelled_check_forwards_termination_and_releases_the_lease(self):
        check = self.checkout("cancelled")
        release = self.root / "release"
        process = subprocess.Popen(
            ["bash", str(check)], env={**self.env, "BLOCK_FILE": str(release)},
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 10
            while not self.log.exists() and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(self.log.exists(), "check did not reach Cargo")
            process.terminate()
            self.assertEqual(process.wait(timeout=5), 143)
            self.assertFalse((check.parents[1] / "pruned").exists())
            cleanup = subprocess.run(
                ["bash", str(check.with_name("prune-target.sh")), "stale"],
                cwd=check.parents[1], env=self.env, capture_output=True, text=True, timeout=5,
            )
            self.assertEqual(cleanup.returncode, 0, cleanup.stderr)
            self.assertTrue((check.parents[1] / "pruned").exists())
        finally:
            release.touch()
            process.wait(timeout=5)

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
        cleanup = subprocess.run(
            ["bash", str(first.with_name("prune-target.sh")), "stale"],
            cwd=first.parents[1], env=self.env, capture_output=True, text=True, timeout=5,
        )
        self.assertIn("managed build/test is running", cleanup.stderr)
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
