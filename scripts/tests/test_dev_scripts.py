"""Behaviour of the development build, pruning, worktree, and database inspection scripts.

Run with `python3 -m unittest discover -s scripts/tests`. build.sh runs
against stub `git`, `cargo`, `sccache` and `uname`; inspect.sh runs
against a disposable database built from the real migrations.
"""

import fcntl
import hashlib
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
DEV_BUILD = ROOT / "scripts" / "build.sh"
INSPECT = ROOT / "scripts" / "sanity" / "inspect.sh"
MIGRATIONS = ROOT / "crates" / "common" / "migrations"

# Logs each build's wrapper; fails as $CARGO_FAILS says while no wrapper is forced off.
CARGO = """if [[ "$1" == clean ]]; then
  echo "$* build-dir=$CARGO_BUILD_BUILD_DIR" >> "$LOG"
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
        self.stub("git", r"""
if [[ "$1 $2" == "worktree list" ]]; then
  printf 'worktree %s\0\0' "$PWD"
else
  pwd
fi
""")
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
            **env,
        }
        result = subprocess.run(
            command or ["/bin/bash", str(DEV_BUILD)], cwd=self.dir,
            env=full_env, capture_output=True, text=True
        )
        lines = self.log.read_text().splitlines() if self.log.exists() else []
        return result, lines


class DevBuild(DevBuildCase):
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


class ManagedBuild(DevBuildCase):
    def setUp(self):
        super().setUp()
        self.prune = ["bash", str(ROOT / "scripts/prune-target.sh")]
        self.debug = self.dir / "target/debug"
        self.debug.mkdir(parents=True)
        (self.debug / "build").mkdir()
        for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
            (self.debug / name).touch()
        self.stub("lsof", "echo n/dev/null\n")

    def test_cleanup_skips_managed_build_and_test_execution_even_without_cargo_lock(self):
        self.stub("cargo", '''touch "$READY"
while [[ ! -e "$RELEASE" ]]; do sleep 0.02; done
exit 37
''')
        commands = (["bash", str(DEV_BUILD)],
                    ["bash", str(ROOT / "scripts/prune-target.sh"), "run", "cargo", "test"])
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
                finally:
                    release.touch()
                    stdout, stderr = process.communicate(timeout=10)
                self.assertEqual(process.returncode, 37, stderr)

    def test_cargo_children_cannot_inherit_permission_to_bypass_the_execution_lease(self):
        self.stub("cargo", '''bash "$CLEANUP_SCRIPT" stale >&2
exit 29
''')
        commands = (["bash", str(DEV_BUILD)],
                    ["bash", str(ROOT / "scripts/prune-target.sh"), "run", "cargo", "test"])
        for command in commands:
            with self.subTest(command=command):
                result, _ = self.run_build(
                    command=command, RUSTC_WRAPPER="",
                    CLEANUP_SCRIPT=str(ROOT / "scripts/prune-target.sh"),
                )
                self.assertEqual(result.returncode, 29, result.stderr)
                self.assertIn("managed build/test is running", result.stderr)

    def test_a_detached_tool_does_not_keep_the_lease_after_its_command_finishes(self):
        self.stub("cargo", '''exec "$PYTHON" "$LAUNCHER"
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
                finally:
                    release.touch()
                    deadline = time.monotonic() + 5
                    while ready.exists() and not stopped.exists() and time.monotonic() < deadline:
                        time.sleep(.02)
                    if ready.exists():
                        self.assertTrue(stopped.exists(), "test daemon did not finish")

    def test_manual_cleanup_refuses_symlinked_output(self):
        (self.debug / "deps").symlink_to(self.dir)
        result, log = self.run_build(command=self.prune)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(log, [])

    def test_manual_cleanup_skips_open_test_executables(self):
        self.stub("lsof", 'echo "n$PWD/target/debug/deps/my-running-test"\n')
        result, log = self.run_build(command=self.prune)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(log, [])

    def test_manual_cleanup_skips_a_locked_profile(self):
        with (self.debug / ".cargo-build-lock").open("w") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            result, log = self.run_build(command=self.prune)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(log, [])

    def test_explicit_full_prune_is_package_scoped_and_cannot_redirect_to_an_external_cache(self):
        (self.dir / "target/release").mkdir()
        result, log = self.run_build(
            command=self.prune,
            CARGO_TARGET_DIR=str(self.dir / "external-cache"),
            CARGO_BUILD_BUILD_DIR=str(self.dir / "external-build"),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(log), 2)
        for profile, line in zip(("dev", "release"), log):
            self.assertIn(f"--profile {profile}", line)
            self.assertIn("--workspace", line)
            self.assertIn(f"--target-dir {self.dir.resolve()}/target", line)
            self.assertIn(f"build-dir={self.dir.resolve()}/target", line)

    def test_wrapper_retry_does_not_trigger_a_second_build_for_cleanup(self):
        result, log = self.run_build(CARGO_FAILS="sccache: error: Operation not permitted")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("rebuilding without it", result.stderr)
        self.assertEqual(log, ["build wrapper=unset", "build wrapper="])

    def test_rejects_a_prune_age_that_is_not_a_number(self):
        result, _ = self.run_build(PRUNE_STALE_DAYS="three")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PRUNE_STALE_DAYS", result.stderr)

    def test_prune_days_zero_turns_pruning_off(self):
        result, log = self.run_build(PRUNE_STALE_DAYS="0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(log, ["build wrapper=unset"])

    def test_a_failed_build_prunes_nothing(self):
        result, _ = self.run_build(CARGO_FAILS="error[E0308]: mismatched types", PRUNE_STALE_DAYS="bad")
        self.assertEqual(result.returncode, 1)
        self.assertNotIn("PRUNE_STALE_DAYS", result.stderr)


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



class Inspect(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.home = Path(cls.tmp.name)
        db = sqlite3.connect(cls.home / "data.db")
        db.execute("PRAGMA foreign_keys = ON")
        for migration in sorted(MIGRATIONS.glob("*.sql")):
            db.executescript(migration.read_text())
        db.executescript(
            """
            INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES
              ('it''s', 'Quoted', 'test', '2026-01-01', '2026-01-01');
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
