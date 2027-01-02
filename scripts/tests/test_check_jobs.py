"""Focused tests for `scripts/check.sh` target routing and sccache fallback."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
CHECK = REPO / "scripts/check.sh"


class CheckScriptTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        self.root = root
        self.log = root / "cargo.log"
        self.log.write_text("")
        (root / "scripts").mkdir()
        shutil.copy(CHECK, root / "scripts/check.sh")
        shutil.copy(REPO / "scripts/clippy.sh", root / "scripts/clippy.sh")
        for crate in ("common", "agent", "server", "cli"):
            cdir = root / "crates" / crate
            cdir.mkdir(parents=True)
            (cdir / "Cargo.toml").write_text(f'[package]\nname = "rushdino-{crate}"\n')
        (root / "crates/desktop").mkdir(parents=True)
        (root / "crates/desktop/Cargo.toml").write_text('[package]\nname = "rushdino-desktop"\n')

        self.bin = root / "bin"
        self.bin.mkdir()
        self._stub(
            "cargo",
            f'echo "wrapper=${{RUSTC_WRAPPER:-}} inc=${{CARGO_INCREMENTAL:-}} jobs=${{CARGO_BUILD_JOBS:-}} args=$*" >> "{self.log}"\n'
            'if [[ "$1" == nextest ]]; then exit 1; fi\n'
            'exit 0\n',
        )
        self._stub(
            "git",
            'if [[ "$1" == merge-base ]]; then echo abc123; exit 0; fi\n'
            'if [[ "$1" == diff ]]; then printf "%b\\n" "${CHANGED:-}"; exit 0; fi\n'
            'exit 0\n',
        )
        self._stub("sccache", 'exit "${SCCACHE_STATUS:-0}"\n')

    def _stub(self, name: str, body: str):
        p = self.bin / name
        p.write_text("#!/usr/bin/env bash\n" + body)
        p.chmod(0o755)

    def run_check(self, *args, **extra_env):
        env = {
            **os.environ,
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "RUSHDINO_NO_NEXTEST": "1",
        }
        for key in ("RUSTC_WRAPPER", "CARGO_INCREMENTAL", "CARGO_BUILD_JOBS"):
            env.pop(key, None)
        env.update(extra_env)
        return subprocess.run(
            ["bash", str(self.root / "scripts/check.sh"), *args],
            cwd=self.root,
            env=env,
            capture_output=True,
            text=True,
            timeout=15,
        )

    def test_focus_scopes_clippy_and_tests_to_single_crate(self):
        res = self.run_check("focus", "server", "--lib", "migration")
        self.assertEqual(res.returncode, 0, res.stderr)
        log = self.log.read_text()
        self.assertIn("wrapper=sccache inc= jobs= args=clippy --locked -p rushdino-server --lib", log)
        self.assertIn("args=test -p rushdino-server --lib migration\n", log)
        self.assertNotIn("--test-threads=3", log)

    def test_focus_without_lib_skips_doctests_and_preserves_caller_jobs(self):
        res = self.run_check("focus", "desktop", CARGO_BUILD_JOBS="8")
        self.assertEqual(res.returncode, 0, res.stderr)
        log = self.log.read_text()
        self.assertIn("jobs=8 args=test --lib --tests\n", log)

        self.log.write_text("")
        res_lib = self.run_check("focus", "desktop", "--lib", "chat")
        self.assertEqual(res_lib.returncode, 0, res_lib.stderr)
        self.assertIn("args=test --lib chat\n", self.log.read_text())

    def test_fast_runs_only_changed_crate_clippy_and_tests_with_incremental_fallback(self):
        res = self.run_check(CHANGED="crates/agent/src/lib.rs", SCCACHE_STATUS="1")
        self.assertEqual(res.returncode, 0, res.stderr)
        log = self.log.read_text()
        self.assertIn("wrapper= inc=1 jobs= args=clippy --locked -p rushdino-agent --all-targets", log)
        self.assertIn("wrapper= inc=1 jobs= args=test -p rushdino-agent --lib --tests\n", log)
        self.assertNotIn("rushdino-server", log)
        self.assertNotIn("--workspace", log)

    def test_fast_skips_workspace_clippy_when_only_desktop_or_scripts_changed(self):
        res = self.run_check(CHANGED="scripts/check.sh")
        self.assertEqual(res.returncode, 0, res.stderr)
        log = self.log.read_text()
        self.assertNotIn("args=clippy", log)
        self.assertNotIn("args=test", log)

        self.log.write_text("")
        res_all = self.run_check(CHANGED="Cargo.toml")
        self.assertEqual(res_all.returncode, 0, res_all.stderr)
        log_all = self.log.read_text()
        self.assertIn("args=clippy --workspace --all-targets --locked", log_all)
        self.assertIn("args=test --workspace --lib --tests\n", log_all)

    def test_focus_scripts_runs_modules_in_parallel_and_propagates_failure(self):
        tests_dir = self.root / "scripts/tests"
        tests_dir.mkdir(parents=True)
        (tests_dir / "test_ok.py").write_text(
            "import unittest\nclass Ok(unittest.TestCase):\n    def test_ok(self): self.assertTrue(True)\n"
        )
        (tests_dir / "test_bad.py").write_text(
            "import unittest\nclass Bad(unittest.TestCase):\n    def test_bad(self): self.fail('boom')\n"
        )
        res = self.run_check("focus", "scripts")
        self.assertEqual(res.returncode, 1)
        self.assertIn("boom", res.stderr)
        self.assertIn("ok test_ok.py", res.stdout)

        (tests_dir / "test_bad.py").unlink()
        ok_res = self.run_check("focus", "scripts")
        self.assertEqual(ok_res.returncode, 0, ok_res.stderr)
        self.assertIn("ok test_ok.py", ok_res.stdout)

    def test_unknown_focus_target_fails_fast(self):
        res = self.run_check("focus", "nonexistent")
        self.assertEqual(res.returncode, 2)
