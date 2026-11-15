"""Behaviour of the development build, test measurement and database inspection scripts.

Run with `python3 -m unittest discover -s scripts/tests`. dev-build.sh runs
against stub `git`, `cargo`, `sccache` and `uname`; inspect.sh runs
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
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEV_BUILD = ROOT / "scripts" / "dev-build.sh"
INSPECT = ROOT / "scripts" / "sanity" / "inspect.sh"
MIGRATIONS = ROOT / "crates" / "common" / "migrations"

# Logs each build's wrapper; fails as $CARGO_FAILS says while no wrapper is forced off.
# Metadata lists the workspace crates `used` and `gone`; JSON build probes must not run.
CARGO = """if [[ "$1" == metadata ]]; then
  [[ -n "$METADATA_FAIL" ]] && exit 101
  printf '{"workspace_members":["used","gone"],"packages":[{"id":"used","name":"used","targets":[{"name":"used","src_path":"%s/crates/used/src/lib.rs","kind":["lib"]}]},{"id":"gone","name":"gone","targets":[{"name":"gone","src_path":"%s/crates/gone/src/lib.rs","kind":["lib"]}]}]}\\n' "$PWD" "$PWD"
  exit 0
fi
if [[ " $* " == *" --message-format=json "* ]]; then
  echo "artifacts wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
  exit 101
fi
if [[ "$1" == clean ]]; then
  echo "clean $*" >> "$LOG"
  exit 0
fi
echo "build wrapper=${RUSTC_WRAPPER-unset}" >> "$LOG"
[[ "$1" == test ]] && exit "${TEST_RC:-0}"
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

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/bash\n" + body)
        path.chmod(0o755)

    def run_build(self, sccache=True, command=None, **env):
        if sccache:
            self.stub("sccache", "exit 0\n")
        full_env = {
            "PATH": f"{self.bin}:/usr/bin:/bin",
            "LOG": str(self.log),
            "CARGO_FAILS": "",
            "METADATA_FAIL": "",
            **env,
        }
        result = subprocess.run(
            command or ["/bin/bash", str(DEV_BUILD)], cwd=self.dir,
            env=full_env, capture_output=True, text=True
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
            ],
        )

    def test_a_compile_error_fails_without_a_rebuild(self):
        result, log = self.run_build(CARGO_FAILS="error[E0308]: mismatched types")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(log, ["build wrapper=unset"])

    def test_builds_without_a_wrapper_when_sccache_is_missing(self):
        result, log = self.run_build(sccache=False, CARGO_FAILS="sccache: error: x")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log, ["build wrapper="])

    def test_keeps_a_wrapper_the_user_chose(self):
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
        git = self.bin / "git"
        git.write_text(f'#!/bin/sh\nprintf "%s\\n" "{self.dir}"\n')
        git.chmod(0o755)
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
        os.utime(self.dsym / "Contents", (0, os.path.getmtime(self.files["old unused"])))
        os.utime(self.dsym, (0, os.path.getmtime(self.files["old unused"])))
        self.fingerprints = self.deps.parent / ".fingerprint"
        (self.fingerprints / f"used-{USED}").mkdir(parents=True)
        source = self.dir / "crates/gone/src/lib.rs"
        source.parent.mkdir(parents=True)
        source.write_text("// workspace source\n")
        self.dep(f"gone-{UNUSED}.d", OLD).write_text(
            f"{self.files['old unused']}: {source}\n"
        )
        os.utime(self.deps / f"gone-{UNUSED}.d", (0, 0))
        source = self.dir / "crates/used/src/lib.rs"
        source.parent.mkdir(parents=True)
        source.write_text("// current workspace source\n")
        info = self.dep(f"used-{USED}.d", OLD)
        info.write_text(f"{self.files['old used']}: {source}\n")
        os.utime(info, (0, 0))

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
        self.assertFalse(any(line.startswith("artifacts ") for line in log))

    def test_retains_old_test_and_check_units_with_fingerprints_without_compiling(self):
        for name, suffix in (("gone", "rmeta"), ("gone", "test")):
            unit = ("c" if suffix == "rmeta" else "d") * 16
            path = self.dep(f"{name}-{unit}.{suffix}", OLD)
            if suffix == "test":
                path.chmod(0o755)
            info = self.dep(f"{name}-{unit}.d", OLD)
            info.write_text(f"{path}: {self.dir}/crates/gone/src/lib.rs\n")
            os.utime(info, (0, 0))
            (self.fingerprints / f"gone-{unit}").mkdir()
            self.files[suffix] = path
        result, log = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("rmeta", self.remaining())
        self.assertIn("test", self.remaining())
        self.assertFalse(any(line.startswith("artifacts ") for line in log))

    def test_dry_run_reports_bytes_without_deleting_or_compiling(self):
        self.stub("sccache", "exit 0\n")
        env = {**os.environ, "PATH": f"{self.bin}:/usr/bin:/bin", "LOG": str(self.log)}
        result = subprocess.run(
            ["bash", str(ROOT / "scripts/prune-target.sh"), "stale", "--dry-run"],
            env=env, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        expected_bytes = (self.deps / f"gone-{UNUSED}.d").stat().st_size + 2
        self.assertIn(f"would remove 1 orphan workspace units, {expected_bytes} bytes", result.stdout)
        self.assertFalse(self.log.exists())

    def test_measurement_cleans_after_success_without_polluting_json_or_recompiling(self):
        command = [sys.executable, str(ROOT / "scripts/measure-tests.py"),
                   "cleanup", "--out-dir", str(self.dir / "evidence")]
        result, log = self.run_build(command=command)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["rc"], 0)
        self.assertNotIn("old unused", self.remaining())
        self.assertEqual(len(log), 1)
        self.assertTrue((self.dir / "evidence/cleanup.log").exists())

    def test_never_deletes_unowned_evidence_that_shares_a_unit_name(self):
        evidence = self.dep(f"gone-{UNUSED}.json", OLD)
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(evidence.exists())

    def test_recent_debug_symbol_content_keeps_the_unit(self):
        (self.dsym / "Contents/new-symbols").write_text("new")
        os.utime(self.dsym / "Contents", (0, 0))
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))

    def test_cleanup_skips_managed_build_and_test_execution_even_without_cargo_lock(self):
        self.stub("cargo-base", CARGO)
        self.stub("cargo", '''if [[ "$1" != metadata ]]; then
  touch "$READY"
  while [[ ! -e "$RELEASE" ]]; do sleep 0.02; done
  exit 37
fi
exec cargo-base "$@"
''')
        commands = (["bash", str(DEV_BUILD)],
                    [sys.executable, str(ROOT / "scripts/measure-tests.py"), "locked",
                     "--out-dir", str(self.dir / "evidence")])
        for command in commands:
            with self.subTest(command=command):
                ready, release = self.dir / "ready", self.dir / "release"
                ready.unlink(missing_ok=True)
                release.unlink(missing_ok=True)
                env = {**os.environ, "PATH": f"{self.bin}:/usr/bin:/bin",
                       "LOG": str(self.log), "RUSTC_WRAPPER": "",
                       "READY": str(ready), "RELEASE": str(release)}
                process = subprocess.Popen(command, cwd=self.dir, env=env,
                                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                try:
                    deadline = time.monotonic() + 10
                    while not ready.exists() and process.poll() is None and time.monotonic() < deadline:
                        time.sleep(0.02)
                    self.assertTrue(ready.exists(), "managed command did not reach Cargo")
                    for mode in (["stale"], []):
                        result = subprocess.run(
                            ["bash", str(ROOT / "scripts/prune-target.sh"), *mode],
                            cwd=self.dir, env=env, capture_output=True, text=True, timeout=10,
                        )
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertIn("managed build/test is running", result.stderr)
                        self.assertEqual(self.remaining(), set(self.files))
                finally:
                    release.touch()
                    stdout, stderr = process.communicate(timeout=10)
                self.assertEqual(process.returncode, 37, stderr)
                self.assertEqual(self.remaining(), set(self.files))

    def test_measurement_failure_preserves_status_and_artifacts(self):
        command = [sys.executable, str(ROOT / "scripts/measure-tests.py"),
                   "failed", "--out-dir", str(self.dir / "evidence")]
        result, _ = self.run_build(command=command, TEST_RC="29")
        self.assertEqual(result.returncode, 29, result.stderr)
        self.assertEqual(json.loads(result.stdout)["rc"], 29)
        self.assertEqual(self.remaining(), set(self.files))

    def test_cargo_children_cannot_inherit_permission_to_bypass_the_execution_lease(self):
        self.stub("cargo-base", CARGO)
        self.stub("cargo", '''if [[ "$1" != metadata ]]; then
  bash "$CLEANUP_SCRIPT" stale >&2
  exit 29
fi
exec cargo-base "$@"
''')
        commands = (["bash", str(DEV_BUILD)],
                    [sys.executable, str(ROOT / "scripts/measure-tests.py"), "child",
                     "--out-dir", str(self.dir / "evidence")],
                    ["bash", str(ROOT / "scripts/prune-target.sh"), "run", "cargo", "test"])
        for command in commands:
            with self.subTest(command=command):
                result, _ = self.run_build(
                    command=command, RUSTC_WRAPPER="",
                    CLEANUP_SCRIPT=str(ROOT / "scripts/prune-target.sh"),
                )
                self.assertEqual(result.returncode, 29, result.stderr)
                evidence = self.dir / "evidence/child.log"
                output = result.stderr + (evidence.read_text() if evidence.exists() else "")
                self.assertIn("managed build/test is running", output)
                self.assertEqual(self.remaining(), set(self.files))

    def test_a_detached_tool_does_not_keep_the_lease_after_its_command_finishes(self):
        self.stub("cargo-base", CARGO)
        self.stub("cargo", '''if [[ "$1" == metadata ]]; then
  exec cargo-base "$@"
fi
exec "$PYTHON" "$LAUNCHER"
''')
        launcher = self.dir / "launch-daemon.py"
        launcher.write_text('''import os, pathlib, subprocess, sys, time
ready = pathlib.Path(os.environ["READY"])
code = """import os, pathlib, time
pathlib.Path(os.environ['READY']).write_text(str(os.getpid()))
while not pathlib.Path(os.environ['RELEASE']).exists():
    time.sleep(.02)
pathlib.Path(os.environ['STOPPED']).touch()
"""
subprocess.Popen([sys.executable, "-c", code], close_fds=False, start_new_session=True,
                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
deadline = time.monotonic() + 5
while not ready.exists() and time.monotonic() < deadline:
    time.sleep(.02)
assert ready.exists(), "daemon failed to start"
sys.exit(29)
''')
        commands = (["bash", str(DEV_BUILD)],
                    [sys.executable, str(ROOT / "scripts/measure-tests.py"), "daemon",
                     "--out-dir", str(self.dir / "evidence")],
                    ["bash", str(ROOT / "scripts/prune-target.sh"), "run", "cargo", "test"])
        for index, command in enumerate(commands):
            with self.subTest(command=command):
                ready = self.dir / f"daemon-{index}.ready"
                release = self.dir / f"daemon-{index}.release"
                stopped = self.dir / f"daemon-{index}.stopped"
                try:
                    result, _ = self.run_build(
                        command=command, RUSTC_WRAPPER="", PYTHON=sys.executable,
                        LAUNCHER=str(launcher), READY=str(ready), RELEASE=str(release),
                        STOPPED=str(stopped),
                    )
                    self.assertEqual(result.returncode, 29, result.stderr)
                    self.assertTrue(ready.exists())
                    os.kill(int(ready.read_text()), 0)
                    self.assertFalse(stopped.exists(), "the daemon must still be running")
                    env = {**os.environ, "PATH": f"{self.bin}:/usr/bin:/bin",
                           "LOG": str(self.log)}
                    following = subprocess.run(
                        ["bash", str(ROOT / "scripts/prune-target.sh"), "run", "true"],
                        cwd=self.dir, env=env, capture_output=True, text=True, timeout=5,
                    )
                    self.assertEqual(following.returncode, 0, following.stderr)
                    self.assertNotIn("managed build/test is running", following.stderr)
                    self.assertNotIn("old unused", self.remaining())
                finally:
                    release.touch()
                    deadline = time.monotonic() + 5
                    while ready.exists() and not stopped.exists() and time.monotonic() < deadline:
                        time.sleep(.02)
                    if ready.exists():
                        self.assertTrue(stopped.exists(), "test daemon did not finish")

    def test_measurement_cleanup_failure_never_changes_test_status(self):
        command = [sys.executable, str(ROOT / "scripts/measure-tests.py"),
                   "cleanup-failed", "--out-dir", str(self.dir / "evidence")]
        result, _ = self.run_build(command=command, METADATA_FAIL="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["rc"], 0)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertIn("keeping artifacts", result.stderr)

    def test_symlinks_and_hardlinks_keep_the_entire_unit(self):
        outside = self.dir / "outside"
        outside.write_text("keep me")
        link = self.dsym / "Contents/link"
        link.symlink_to(outside)
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(outside.read_text(), "keep me")
        self.assertEqual(self.remaining(), set(self.files))
        link.unlink()
        os.link(self.files["old unused"], self.dir / "running-dev-copy")
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))

    def test_symlinked_deps_directory_is_not_traversed(self):
        outside = self.dir / "outside-deps"
        self.deps.rename(outside)
        self.deps.symlink_to(outside, target_is_directory=True)
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("refusing symlinked", result.stderr)
        self.assertEqual(self.remaining(), set(self.files))

    def test_explicit_full_prune_is_package_scoped_and_cannot_redirect_to_an_external_cache(self):
        (self.dir / "target/release").mkdir()
        result, log = self.run_build(
            command=["bash", str(ROOT / "scripts/prune-target.sh")],
            CARGO_TARGET_DIR=str(self.dir / "external-cache"),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(log), 2)
        for profile, line in zip(("dev", "release"), log):
            self.assertIn(f"--profile {profile}", line)
            self.assertIn("-p used -p gone", line)
            self.assertIn(f"--target-dir {self.dir}/target", line)

    def test_wrapper_retry_does_not_trigger_a_second_build_for_cleanup(self):
        result, log = self.run_build(CARGO_FAILS="sccache: error: Operation not permitted")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log[:2], ["build wrapper=unset", "build wrapper="])
        self.assertFalse(any(line.startswith("artifacts ") for line in log))

    def test_keeps_units_without_workspace_dep_info(self):
        (self.deps / f"gone-{UNUSED}.d").unlink()
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))

    def test_skips_pruning_while_another_build_holds_the_lock(self):
        lock = self.dir / "target" / "debug" / ".cargo-lock"
        with open(lock, "w") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            result, log = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertNotIn("artifacts wrapper=unset", log)

    def test_recent_sibling_keeps_the_whole_unit(self):
        os.utime(self.files["old unused object"], None)
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))

    def test_keeps_everything_when_listing_workspace_crates_fails(self):
        result, _ = self.run_build(METADATA_FAIL="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.remaining(), set(self.files))
        self.assertIn("prune-target", result.stderr)

    def test_holds_cargo_lock_before_metadata_until_cleanup_finishes(self):
        self.stub("cargo-base", CARGO)
        self.stub("cargo", '''if [[ "$1" == metadata ]]; then
  python3 - <<'PY'
import fcntl
with open("target/debug/.cargo-lock", "r+") as held:
    try:
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        open("locked-during-metadata", "w").close()
PY
fi
exec cargo-base "$@"
''')
        result, _ = self.run_build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.dir / "locked-during-metadata").exists())
        self.assertNotIn("old unused", self.remaining())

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


class WorktreeScope(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="scope repo ")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.env = {**os.environ, "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
                    "GIT_AUTHOR_NAME": "Scope trial", "GIT_AUTHOR_EMAIL": "trial@example.invalid",
                    "GIT_COMMITTER_NAME": "Scope trial", "GIT_COMMITTER_EMAIL": "trial@example.invalid"}
        self.git("init", "-b", "dev")
        (self.root / ".gitignore").write_text("operator-notes/\n")
        self.git("add", ".gitignore")
        self.git("commit", "-m", "fixture")

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, env=self.env,
                              capture_output=True, text=True, check=True).stdout.strip()

    def script(self, name, *args):
        return subprocess.run(["bash", str(ROOT / "scripts/worktree" / name), *args],
                              cwd=self.root, env=self.env, capture_output=True, text=True)

    def create(self, branch):
        result = self.script("create.sh", branch, "--no-setup")
        self.assertEqual(result.returncode, 0, result.stderr)
        return Path(result.stdout.strip())

    def test_targeted_removal_confirms_disposal_and_requires_force_only_for_dirty_files(self):
        owned = self.create("fix/owned")
        retained = self.create("fix/retained")
        for options in ([], ["--force"]):
            result = self.script("remove.sh", "fix/owned", *options)
            self.assertNotEqual(result.returncode, 0, result.stderr)
            self.assertTrue(owned.exists())
        for path in (owned, retained):
            (path / "operator-notes").mkdir()
            (path / "operator-notes/keep.txt").write_text("unfinished operator work\n")
        self.git("worktree", "lock", str(owned), "--reason", "active task")
        for options in ([], ["--force"], ["--confirm-disposable"],
                        ["--confirm-disposable", "--force"]):
            with self.subTest(options=options):
                result = self.script("remove.sh", "fix/owned", *options)
                self.assertNotEqual(result.returncode, 0, result.stderr)
                self.assertTrue((owned / "operator-notes/keep.txt").exists())
        self.git("worktree", "unlock", str(owned))
        result = self.script("remove.sh", "fix/owned", "--confirm-disposable")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(owned.exists())
        self.assertEqual((retained / "operator-notes/keep.txt").read_text(), "unfinished operator work\n")
        self.assertTrue(self.git("rev-parse", "--verify", "fix/owned"))
        self.create("fix/owned")
        for name, contents in ((".gitignore", "changed tracked file\n"),
                               ("unfinished.txt", "untracked work\n")):
            with self.subTest(name=name):
                file = owned / name
                original = file.read_text() if file.exists() else None
                file.write_text(contents)
                result = self.script("remove.sh", "fix/owned", "--confirm-disposable")
                self.assertNotEqual(result.returncode, 0, result.stderr)
                self.assertEqual(file.read_text(), contents)
                if original is not None:
                    file.write_text(original)
        result = self.script("remove.sh", "fix/owned", "--confirm-disposable", "--force")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(owned.exists())

    def test_gc_only_previews_and_creation_counts_all_linked_worktrees(self):
        owned = self.create("fix/owned")
        self.git("-C", str(owned), "commit", "--allow-empty", "-m", "completed")
        self.git("merge", "--ff-only", "fix/owned")
        foreign = self.root / "other-tool"
        self.git("worktree", "add", "-b", "fix/foreign", str(foreign))
        result = self.script("create.sh", "fix/third", "--no-setup")
        self.assertNotEqual(result.returncode, 0, result.stderr)
        self.assertFalse(self.root.joinpath(".rushdino/worktrees/fix-third").exists())
        self.assertEqual(self.create("fix/owned"), owned)
        for options in ([], ["--dry-run"], ["--delete-branches"]):
            result = self.script("gc.sh", "--into", "dev", *options)
            self.assertTrue(owned.exists(), result.stderr)
            self.assertTrue(foreign.exists(), result.stderr)
            if options != ["--delete-branches"]:
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("fix-owned", result.stdout)

    def test_explicit_hook_installation_preserves_existing_hook_and_rejects_extra_arguments(self):
        hook = self.root / ".git/hooks/post-merge"
        hook.write_text("#!/bin/sh\necho operator-hook\n")
        command = ["bash", str(ROOT / "scripts/prune-target.sh"), "install"]
        result = subprocess.run([*command, "unexpected"], cwd=self.root, env=self.env,
                                capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(hook.read_text(), "#!/bin/sh\necho operator-hook\n")
        for _ in range(2):
            result = subprocess.run(command, cwd=self.root, env=self.env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("shared by every worktree", result.stdout)
        content = hook.read_text()
        self.assertTrue(content.startswith("#!/bin/sh\necho operator-hook\n"))
        self.assertEqual(content.count("prune-target.sh"), 1)


class DeadcodeScope(unittest.TestCase):
    def test_scan_handles_uncommitted_deletions_and_still_reports_existing_code(self):
        with tempfile.TemporaryDirectory(prefix="deadcode deletions ") as directory:
            root = Path(directory)
            (root / "scripts").mkdir()
            shutil.copy(ROOT / "scripts/deadcode.py", root / "scripts/deadcode.py")
            (root / "Cargo.toml").write_text("[workspace]\nmembers = []\n")
            source = root / "crates/example/src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text("pub fn genuinely_unused() {}\n")
            removed = source / "removed.rs"
            removed.write_text("pub fn retired() {}\n")
            subprocess.run(["git", "init"], cwd=root, capture_output=True, check=True)
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            removed.unlink()
            dep_info = root / "target/debug/deps/example.d"
            dep_info.parent.mkdir(parents=True)
            dep_info.write_text("example: crates/example/src/lib.rs crates/example/src/removed.rs\n")

            result = subprocess.run([sys.executable, "scripts/deadcode.py"], cwd=root,
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("crates/example/src/lib.rs:1 fn genuinely_unused", result.stdout)
            self.assertIn("orphan-files: 0", result.stdout)
            self.assertNotIn("removed.rs", result.stdout + result.stderr)
            self.assertNotIn("Traceback", result.stderr)

    def test_rust_semantic_scan_never_builds_swift_without_explicit_selection(self):
        with tempfile.TemporaryDirectory(prefix="deadcode scope ") as directory:
            root = Path(directory)
            (root / "scripts").mkdir()
            shutil.copy(ROOT / "scripts/deadcode.py", root / "scripts/deadcode.py")
            (root / "Cargo.toml").write_text("[workspace]\nmembers = []\n")
            (root / "macos").mkdir()
            subprocess.run(["git", "init"], cwd=root, capture_output=True, check=True)
            subprocess.run(["git", "add", "Cargo.toml"], cwd=root, check=True)
            tools = root / "bin"
            tools.mkdir()
            log = root / "calls"
            for name, body in {
                "rust-analyzer": 'echo rust >> "$LOG"; : > "$4"',
                "swift": 'echo swift >> "$LOG"',
                "periphery": 'echo periphery >> "$LOG"; echo header',
            }.items():
                path = tools / name
                path.write_text("#!/bin/sh\n" + body + "\n")
                path.chmod(0o755)
            env = {**os.environ, "PATH": f"{tools}:{os.environ['PATH']}", "LOG": str(log),
                   "RUST_ANALYZER": "rust-analyzer"}
            for options, expected in ((["--full"], ["rust"]),
                                      (["--swift"], ["swift", "periphery"]),
                                      (["--full", "--swift"], ["rust", "swift", "periphery"])):
                with self.subTest(options=options):
                    log.unlink(missing_ok=True)
                    result = subprocess.run([sys.executable, "scripts/deadcode.py", *options],
                                            cwd=root, env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(log.read_text().splitlines(), expected)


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
            commands = (["messages"], ["runs"], ["spans", "3"])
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
