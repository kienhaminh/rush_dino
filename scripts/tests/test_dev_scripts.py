"""Behaviour of scripts/dev-build.sh and scripts/sanity/inspect.sh.

Run with `python3 -m unittest discover -s scripts/tests`. dev-build.sh runs
against stub `git`, `cargo`, `sccache`, `uname` and `codesign`; inspect.sh runs
against a disposable database built from the real migrations.
"""

import fcntl
import hashlib
import json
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
# A --message-format=json build prints $ARTIFACT as the one artifact the workspace uses,
# after $FILLER_LINES unrelated messages; with $HOLD_LOCK set it leaves a process holding
# the build lock, as a build started just after it would. `metadata` lists the workspace
# crates `used` and `gone`.
CARGO = """if [[ "$1" == metadata ]]; then
  [[ -n "$METADATA_FAIL" ]] && exit 101
  echo '{"packages":[{"name":"used","targets":[{"name":"used","kind":["lib"]}]},{"name":"gone","targets":[{"name":"gone","kind":["lib"]}]}]}'
  exit 0
fi
if [[ " $* " == *" --message-format=json "* ]]; then
  echo "artifacts wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
  [[ -n "$ARTIFACTS_FAIL" ]] && exit 101
  for ((i = 0; i < ${FILLER_LINES:-0}; i++)); do
    printf '{"reason":"build-script-executed","padding":"%0500d"}\\n' "$i"
  done
  printf '{"reason":"compiler-artifact","filenames":["%s"]}\\n{"reason":"build-finished"}\\n' "$ARTIFACT"
  if [[ -n "$HOLD_LOCK" ]]; then
    perl -MFcntl=:flock -e 'open(my $f, ">>", $ARGV[0]) or die; flock($f, LOCK_EX) or die; open(my $r, ">", $ARGV[1]); close $r; sleep 5' target/debug/.cargo-lock "$HOLD_LOCK" &
    while [[ ! -e "$HOLD_LOCK" ]]; do sleep 0.05; done
  fi
  exit 0
fi
echo "build wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
if [[ -z "${RUSTC_WRAPPER+set}" && -n "$CARGO_FAILS" ]]; then
  echo "$CARGO_FAILS" >&2
  exit 101
fi
"""


class DevBuildCase(unittest.TestCase):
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
            "ARTIFACTS_FAIL": "",
            "METADATA_FAIL": "",
            "HOLD_LOCK": "",
            "ARTIFACT": str(self.dir / "target/debug/deps" / f"libused-{USED}.rlib"),
            **env,
        }
        result = subprocess.run(
            ["/bin/bash", str(DEV_BUILD)], env=full_env, capture_output=True, text=True
        )
        lines = self.log.read_text().splitlines() if self.log.exists() else []
        return result, lines


class DevBuild(DevBuildCase):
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


class MeasureFilter(DevBuildCase):
    def test_preserves_status_and_summary_including_compile_failure(self):
        for code, output, passed in (
            (0, "test result: ok. 3 passed; 0 failed; 2 ignored", 3),
            (17, "test result: FAILED. 3 passed; 1 failed; 2 ignored", 3),
            (101, "error: could not compile test", 0),
        ):
            with self.subTest(code=code):
                self.stub("cargo", f'echo "{output}"\nexit {code}\n')
                out = self.dir / f"filter-{code}"
                result = subprocess.run(
                    ["/bin/bash", str(ROOT / "scripts/measure-filter.sh"), "probe", "test"],
                    env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}", "OUT_DIR": str(out)},
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, code, result.stderr)
                summary = json.loads((out / "probe.json").read_text())
                self.assertEqual(summary["rc"], code)
                self.assertEqual(summary["pass"], passed)
                self.assertEqual((out / "probe.log").read_text().strip(), output)


class MeasureWorkspaceWall(DevBuildCase):
    def test_preserves_cargo_status_and_writes_the_summary_on_success_and_failure(self):
        for code in (0, 17):
            with self.subTest(code=code):
                self.stub("cargo", f'echo "test result: ok. 3 passed; 0 failed; 2 ignored"\nexit {code}\n')
                out = self.dir / f"result-{code}"
                result = subprocess.run(
                    ["/bin/bash", str(ROOT / "scripts/measure-workspace-wall.sh"), "probe", str(out)],
                    env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"},
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, code, result.stderr)
                summary = json.loads((out / "probe-wall.json").read_text())
                self.assertEqual(summary["rc"], code)
                self.assertEqual(summary["pass"], 3)
                self.assertEqual(summary["ignored"], 2)
                self.assertIn("DONE_WALL_probe", result.stdout)
                self.assertIn("3 passed", (out / "probe-wall.log").read_text())


USED = "a" * 16
UNUSED = "b" * 16
OLD = 4 * 86400


class DevBuildPrunesStaleDeps(DevBuildCase):
    def setUp(self):
        super().setUp()
        self.deps = self.dir / "target" / "debug" / "deps"
        self.deps.mkdir(parents=True)
        self.files = {
            "old used": self.dep(f"libused-{USED}.rlib", OLD),
            "old used object": self.dep(f"used-{USED}.used.abc-cgu.0.rcgu.o", OLD),
            "old unused": self.dep(f"libgone-{UNUSED}.rlib", OLD),
            "old unused object": self.dep(f"gone-{UNUSED}.gone.abc-cgu.0.rcgu.o", OLD),
            "recent unused": self.dep(f"libnew-{'c' * 16}.rlib", 2 * 86400),
            "old without a hash": self.dep("README", OLD),
            "old third-party": self.dep(f"libserde-{UNUSED}.rlib", OLD),
        }
        self.dsym = self.deps / f"gone-{UNUSED}.dSYM"
        (self.dsym / "Contents").mkdir(parents=True)
        os.utime(self.dsym, (0, os.path.getmtime(self.files["old unused"])))

    def dep(self, name, age):
        path = self.deps / name
        path.write_text("x")
        stamp = os.path.getmtime(path) - age
        os.utime(path, (stamp, stamp))
        return path

    def remaining(self):
        return {label for label, path in self.files.items() if path.exists()}

    def test_removes_old_artifacts_the_workspace_build_no_longer_uses(self):
        result, log = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            self.remaining(),
            {"old used", "old used object", "recent unused", "old without a hash", "old third-party"},
        )
        self.assertFalse(self.dsym.exists())
        self.assertEqual(log[-1], "artifacts wrapper=unset")

    def test_lists_artifacts_with_the_wrapper_that_built(self):
        result, log = self.run_build(CARGO_FAILS="sccache: error: Operation not permitted")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log[-1], "artifacts wrapper=")

    def test_keeps_everything_when_listing_artifacts_fails(self):
        result, _ = self.run_build(ARTIFACTS_FAIL="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertIn("prune-target", result.stderr)

    def test_skips_pruning_while_another_build_holds_the_lock(self):
        lock = self.dir / "target" / "debug" / ".cargo-lock"
        with open(lock, "w") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            result, log = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertNotIn("artifacts wrapper=unset", log)

    def test_reads_an_artifact_list_larger_than_the_environment_allows(self):
        result, _ = self.run_build(FILLER_LINES="3000")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("old unused", self.remaining())

    def test_keeps_everything_when_listing_workspace_crates_fails(self):
        result, _ = self.run_build(METADATA_FAIL="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertIn("prune-target", result.stderr)

    def test_deletes_nothing_when_a_build_takes_the_lock_after_listing(self):
        result, _ = self.run_build(HOLD_LOCK=str(self.dir / "held"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertIn("skipping stale pruning", result.stderr)

    def test_rejects_a_prune_age_that_is_not_a_number(self):
        result, _ = self.run_build(PRUNE_STALE_DAYS="three")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertIn("PRUNE_STALE_DAYS", result.stderr)

    def test_prune_days_zero_turns_pruning_off(self):
        result, log = self.run_build(PRUNE_STALE_DAYS="0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertNotIn("artifacts wrapper=unset", log)

    def test_a_failed_build_prunes_nothing(self):
        result, _ = self.run_build(CARGO_FAILS="error[E0308]: mismatched types")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.remaining(), set(self.files))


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
