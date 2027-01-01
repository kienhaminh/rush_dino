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
            f'echo "wrapper=${{RUSTC_WRAPPER:-}} args=$*" >> "{self.log}"\n'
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
            **extra_env,
        }
        env.pop("RUSTC_WRAPPER", None)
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
        self.assertIn("wrapper=sccache args=clippy --locked -p rushdino-server --lib", log)
        self.assertIn("args=test -p rushdino-server --lib migration -- --test-threads=3", log)

    def test_fast_runs_only_changed_crate_tests_and_falls_back_when_sccache_fails(self):
        res = self.run_check(CHANGED="crates/agent/src/lib.rs", SCCACHE_STATUS="1")
        self.assertEqual(res.returncode, 0, res.stderr)
        log = self.log.read_text()
        self.assertIn("wrapper= args=test -p rushdino-agent -- --test-threads=3", log)
        self.assertNotIn("rushdino-server", log)

    def test_unknown_focus_target_fails_fast(self):
        res = self.run_check("focus", "nonexistent")
        self.assertEqual(res.returncode, 2)
