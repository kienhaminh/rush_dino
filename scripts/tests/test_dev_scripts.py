"""Behaviour of scripts/dev-build.sh and scripts/sanity/inspect.sh.

Run with `python3 -m unittest discover -s scripts/tests`. dev-build.sh runs
against stub `git`, `cargo`, `sccache`, `uname` and `codesign`; inspect.sh runs
against a disposable database built from the real migrations.
"""

import hashlib
import os
import shutil
import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEV_BUILD = ROOT / "scripts" / "dev-build.sh"
INSPECT = ROOT / "scripts" / "sanity" / "inspect.sh"
MIGRATIONS = ROOT / "crates" / "common" / "migrations"

# Logs each build's wrapper; fails as $CARGO_FAILS says while no wrapper is forced off.
CARGO = """echo "build wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
if [[ -z "${RUSTC_WRAPPER+set}" && -n "$CARGO_FAILS" ]]; then
  echo "$CARGO_FAILS" >&2
  exit 101
fi
"""


class DevBuild(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.bin = self.dir / "bin"
        self.bin.mkdir()
        self.log = self.dir / "log"
        self.stub("git", f'echo "{self.dir}"\n')
        self.stub("cargo", CARGO)
        self.stub("uname", 'echo "${UNAME:-Darwin}"\n')
        self.stub("codesign", 'echo "codesign $*" >> "$LOG"\n')

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/bash\n" + body)
        path.chmod(0o755)

    def run_build(self, sccache=True, **env):
        if sccache:
            self.stub("sccache", "exit 0\n")
        full_env = {
            "PATH": f"{self.bin}:/usr/bin:/bin",
            "LOG": str(self.log),
            "CARGO_FAILS": "",
            **env,
        }
        result = subprocess.run(
            ["/bin/bash", str(DEV_BUILD)], env=full_env, capture_output=True, text=True
        )
        lines = self.log.read_text().splitlines() if self.log.exists() else []
        return result, lines

    def test_rebuilds_without_sccache_when_sccache_fails(self):
        result, log = self.run_build(CARGO_FAILS="sccache: error: Operation not permitted")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("rebuilding without it", result.stderr)
        self.assertEqual(
            log,
            [
                "build wrapper=unset",
                "build wrapper=",
                "codesign --force --sign - target/debug/rushdino-supervisor",
            ],
        )

    def test_a_compile_error_fails_without_a_rebuild_or_signing(self):
        result, log = self.run_build(CARGO_FAILS="error[E0308]: mismatched types")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(log, ["build wrapper=unset"])

    def test_builds_without_a_wrapper_when_sccache_is_missing(self):
        result, log = self.run_build(sccache=False, CARGO_FAILS="sccache: error: x")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log[0], "build wrapper=")
        self.assertEqual(len(log), 2)

    def test_keeps_a_wrapper_the_user_chose_and_signs_only_on_macos(self):
        result, log = self.run_build(RUSTC_WRAPPER="my-wrapper", UNAME="Linux")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log, ["build wrapper=my-wrapper"])


class Inspect(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.home = Path(cls.tmp.name)
        db = sqlite3.connect(cls.home / "data.db")
        for migration in sorted(MIGRATIONS.glob("*.sql")):
            db.executescript(migration.read_text())
        db.executescript(
            """
            INSERT OR IGNORE INTO conversations (id, title, source, created_at, updated_at) VALUES
              ('it''s', 'Quoted', 'test', '2026-01-01', '2026-01-01'),
              ('desktop', 'Desktop', 'test', '2026-01-01', '2026-01-01');
            INSERT INTO messages (id, conversation_id, role, content, created_at) VALUES
              ('m1', 'it''s', 'user', 'a quoted conversation', '2026-01-01'),
              ('m2', 'desktop', 'user', 'hello from desktop', '2026-01-02');
            """
        )
        db.commit()
        db.close()

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def inspect(self, *args, home=None, path=None):
        env = {**os.environ, "RUSHDINO_HOME": str(home or self.home)}
        if path:
            env["PATH"] = f"{path}:{env['PATH']}"
        return subprocess.run(
            [str(INSPECT), *args], env=env, capture_output=True, text=True
        )

    def digest(self):
        return hashlib.sha256((self.home / "data.db").read_bytes()).hexdigest()

    def test_every_subcommand_opens_the_database_read_only(self):
        with tempfile.TemporaryDirectory() as shim:
            calls = Path(shim) / "calls"
            sqlite = Path(shim) / "sqlite3"
            sqlite.write_text(
                f'#!/bin/sh\necho "$1" >> "{calls}"\nexec "{shutil.which("sqlite3")}" "$@"\n'
            )
            sqlite.chmod(0o755)
            before = self.digest()
            commands = (["messages"], ["runs"], ["works"], ["folders"], ["spans", "3"])
            for args in commands:
                with self.subTest(args=args):
                    result = self.inspect(*args, path=shim)
                    self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(calls.read_text().split(), ["-readonly"] * len(commands))
        self.assertEqual(self.digest(), before)

    def test_messages_selects_one_conversation_even_with_a_quote_in_its_id(self):
        quoted = self.inspect("messages", "it's", "5").stdout
        self.assertIn("a quoted conversation", quoted)
        self.assertNotIn("hello from desktop", quoted)
        self.assertIn("hello from desktop", self.inspect("messages").stdout)

    def test_rejects_bad_counts_unknown_commands_and_a_missing_database(self):
        for args in (["runs", "0"], ["spans", "3;DROP TABLE messages"], ["nope"], []):
            with self.subTest(args=args):
                self.assertEqual(self.inspect(*args).returncode, 2)
        with tempfile.TemporaryDirectory() as empty:
            missing = self.inspect("runs", home=empty)
        self.assertEqual(missing.returncode, 1)
        self.assertIn("no database", missing.stderr)


if __name__ == "__main__":
    unittest.main()
