"""Behaviour of the development build, test measurement and database inspection scripts.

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
import sys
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


class MeasureTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="measure 'tests ")
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.bin = self.dir / "bin"
        self.bin.mkdir()
        self.calls = self.dir / "calls.jsonl"
        self.out = self.dir / "evidence 'quoted"
        cargo = self.bin / "cargo"
        cargo.write_text(f"#!{sys.executable}\n" + '''
import json, os, sys
with open(os.environ["CALLS"], "a") as log:
    log.write(json.dumps({"argv": sys.argv[1:], "wrapper": os.environ.get("RUSTC_WRAPPER"),
                          "out_dir": os.environ.get("OUT_DIR")}) + "\\n")
stage = "COMPILE" if "--no-run" in sys.argv else "RUN"
sys.stdout.write(os.environ.get(stage + "_OUTPUT", ""))
sys.stdout.flush()
sys.stderr.write(os.environ.get(stage + "_STDERR", ""))
sys.exit(int(os.environ.get(stage + "_RC", "0")))
''')
        cargo.chmod(0o755)

    def measure(self, *options, cargo_args=None, **env):
        command = [sys.executable, str(ROOT / "scripts/measure-tests.py"),
                   "probe 'label", "--out-dir", str(self.out), *options]
        if cargo_args is not None:
            command.extend(["--", *cargo_args])
        result = subprocess.run(
            command, cwd=self.dir, capture_output=True, text=True,
            env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}",
                 "CALLS": str(self.calls), **env},
        )
        summary = json.loads((self.out / "probe 'label.json").read_text())
        calls = [json.loads(line) for line in self.calls.read_text().splitlines()]
        return result, summary, calls

    def test_counts_only_the_final_summary_per_cargo_target_including_doc_tests(self):
        output = """    Running unittests src/lib.rs (target/debug/deps/first-123)
running 1 test
test result: ok. 99 passed; 0 failed; 8 ignored; 0 measured; 0 filtered out
test security::cancellation ... ok
test result: ok. 3 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out
    Running tests/it/main.rs (target/debug/deps/it-456)
test result: FAILED. 0 passed; 7 failed; 0 ignored; 0 measured; 0 filtered out
test cancellation::nested_child ... ok
test result: ok. 5 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
   Doc-tests first
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
   Doc-tests second
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
"""
        result, summary, calls = self.measure(RUN_OUTPUT=output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[0]["argv"], ["test", "--workspace", "--no-fail-fast"])
        self.assertEqual((summary["pass"], summary["fail"], summary["ignored"]), (10, 0, 3))
        self.assertEqual(len(summary["targets"]), 4)
        self.assertEqual(summary["missing_summaries"], [])
        self.assertEqual((self.out / "probe 'label.log").read_text(), output)
        self.assertEqual(json.loads(result.stdout), summary)
        self.assertGreaterEqual(summary["secs"], 0)

    def test_preserves_exact_cargo_status_including_missing_summaries(self):
        for code, output, passed in (
            (0, "    Running tests/it.rs (target/debug/deps/it)\n"
                "test result: ok. 3 passed; 0 failed; 2 ignored\n", 3),
            (17, "    Running tests/it.rs (target/debug/deps/it)\n"
                 "test security::cancel ... FAILED\n"
                 "test result: FAILED. 3 passed; 1 failed; 2 ignored\n", 3),
            (101, "error: could not compile test\n", 0),
            (23, "    Running tests/it.rs (target/debug/deps/it)\ncrashed\n", 0),
            (0, "no libtest summary\n", 0),
        ):
            with self.subTest(code=code, output=output):
                result, summary, _ = self.measure(RUN_OUTPUT=output, RUN_RC=str(code))
                self.assertEqual(result.returncode, code, result.stderr)
                self.assertEqual(summary["rc"], code)
                self.assertEqual(summary["pass"], passed)
                self.assertEqual(summary["fail"], 1 if code == 17 else 0)
                self.assertEqual(summary["has_test_summary"], passed > 0)
                if code == 23:
                    self.assertEqual(len(summary["missing_summaries"]), 1)
                self.assertEqual((self.out / "probe 'label.log").read_text(), output)

    def test_compile_first_forwards_build_options_but_not_libtest_options(self):
        args = ["test", "-p", "rushdino-server", "--test", "it", "--manifest-path",
                "a 'quoted path/Cargo.toml", "--", "security::cancellation",
                "--exact", "--nocapture", "--test-threads=1"]
        output = "    Running tests/it.rs (target/debug/deps/it)\n"
        output += "test result: ok. 1 passed; 0 failed; 0 ignored\n"
        result, summary, calls = self.measure(
            "--compile-first", cargo_args=args, RUN_OUTPUT=output,
            COMPILE_OUTPUT="compiled\n", COMPILE_STDERR="compile stderr\n",
            RUSTC_WRAPPER="chosen wrapper", OUT_DIR="inherited build output",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([call["argv"] for call in calls], [args[:7] + ["--no-run"], args])
        self.assertTrue(all(call["wrapper"] == "chosen wrapper" for call in calls))
        self.assertTrue(all(call["out_dir"] == "inherited build output" for call in calls))
        self.assertEqual(summary["compile"]["rc"], 0)
        self.assertGreaterEqual(summary["compile"]["secs"], 0)
        self.assertEqual(summary["command"], ["cargo", *args])
        self.assertEqual((self.out / "probe 'label-compile.log").read_text(),
                         "compiled\ncompile stderr\n")

    def test_compile_first_stops_on_failure_and_retains_its_exact_status(self):
        result, summary, calls = self.measure(
            "--compile-first", COMPILE_RC="86", COMPILE_STDERR="compile failed\n",
        )
        self.assertEqual(result.returncode, 86, result.stderr)
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0]["argv"], ["test", "--workspace", "--no-fail-fast", "--no-run"])
        self.assertEqual(summary["rc"], 86)
        self.assertEqual(summary["compile"]["rc"], 86)
        self.assertIsNone(summary["secs"])
        self.assertEqual(summary["targets"], [])
        self.assertFalse((self.out / "probe 'label.log").exists())
        self.assertEqual((self.out / "probe 'label-compile.log").read_text(), "compile failed\n")

    def test_compile_success_does_not_mask_test_failure(self):
        result, summary, calls = self.measure("--compile-first", RUN_RC="29", RUN_STDERR="aborted\n")
        self.assertEqual(result.returncode, 29, result.stderr)
        self.assertEqual(len(calls), 2)
        self.assertEqual(summary["rc"], 29)
        self.assertEqual(summary["compile"]["rc"], 0)
        self.assertEqual((self.out / "probe 'label.log").read_text(), "aborted\n")

    def test_color_and_zero_test_targets_and_explicit_filters_are_preserved(self):
        output = "\x1b[1m\x1b[32m   Doc-tests\x1b[0m sample\n"
        output += "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out\n"
        args = ["test", "--doc", "--", "a 'quoted filter", "--ignored", "--exact"]
        result, summary, calls = self.measure(cargo_args=args, RUN_STDERR=output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[0]["argv"], args)
        self.assertTrue(summary["has_test_summary"])
        self.assertEqual(summary["targets"][0]["target"], "Doc-tests sample")
        self.assertEqual(summary["targets"][0]["result"], {"pass": 0, "fail": 0, "ignored": 0})
        self.assertEqual((self.out / "probe 'label.log").read_text(), output)

    def test_missing_target_summary_does_not_reuse_the_previous_target_result(self):
        output = "    Running tests/first.rs (target/debug/deps/first)\n"
        output += "test result: ok. 4 passed; 0 failed; 0 ignored\n"
        output += "    Running tests/second.rs (target/debug/deps/second)\naborted\n"
        result, summary, _ = self.measure(RUN_OUTPUT=output, RUN_RC="101")
        self.assertEqual(result.returncode, 101, result.stderr)
        self.assertEqual(summary["pass"], 4)
        self.assertIsNone(summary["targets"][1]["result"])
        self.assertEqual(summary["missing_summaries"], ["Running tests/second.rs (target/debug/deps/second)"])

    def test_quiet_unscoped_summaries_are_flagged_instead_of_double_counted(self):
        output = "test result: ok. 99 passed; 0 failed; 0 ignored\n"
        output += "test result: ok. 2 passed; 0 failed; 0 ignored\n"
        result, summary, calls = self.measure(cargo_args=["test", "-q"], RUN_OUTPUT=output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[0]["argv"], ["test", "-q"])
        self.assertEqual(summary["unscoped_summaries"], 2)
        self.assertFalse(summary["has_test_summary"])
        self.assertEqual(summary["pass"], 0)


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
