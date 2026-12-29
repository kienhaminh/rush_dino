"""Exercise the actual shell entry point on disposable Cargo 1.100 layouts."""

import fcntl
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "prune-target.sh"


class CargoPrune(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.desktop = self.root / "crates/desktop"
        self.env = dict(PRUNE_RETRY_SECONDS="0", PATH=f"{self.root}:/usr/bin:/bin", PRUNE_ROOT_GIB="0.000001",
                        PRUNE_DESKTOP_GIB="0.000001")
        self.stub("git", r'''case "$1" in
  diff) exit 1 ;;
  worktree) printf 'worktree %s\0\0' "$PWD" ;;
  *) echo "$PWD" ;;
esac''')
        self.stub("cargo", """test "$1" = metadata || exit 1
echo '{"workspace_members":["app"],"packages":[{"name":"app","id":"app","targets":[{"src_path":"'"$PWD"'/src/lib.rs"}]}]}'""")

        self.stub("lsof", "echo n/dev/null")
        for root in [self.root, self.desktop]:
            profile = root / "target/debug"
            profile.mkdir(parents=True)
            for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
                (profile / name).touch()
        self.old = self.unit(1)
        self.new = self.unit(2)

    def stub(self, name, command):
        path = self.root / name
        path.write_text("#!/bin/sh\n" + command + "\n")
        path.chmod(0o755)

    def unit(self, number, root=None, deps=(), features="[]", kind="lib"):
        key = f"{number:016x}"
        unit = (root or self.root) / "target/debug/build/app" / key
        fp, out = unit / "fingerprint", unit / "out"
        fp.mkdir(parents=True)
        out.mkdir()
        stamp = fp / f"{kind}-app"
        stamp.write_text(number.to_bytes(8, "little").hex())
        stamp.with_suffix(".json").write_text(json.dumps(dict(
            deps=[[1, "app", False, dep] for dep in deps], features=features,
            compile_kind=0, profile=1, rustflags=[],
        )))
        (out / f"app-{key}.d").write_text("out: src/lib.rs\n")
        (out / f"libapp-{key}.rlib").write_text("data")
        for path in unit.glob("*/*"):
            os.utime(path, (number, number))
        return unit

    def invoke(self, *args, **env):
        return subprocess.run(["bash", str(SCRIPT), *args], cwd=self.root,
                              env={**self.env, **env}, text=True, capture_output=True,
                              check=True, timeout=10)

    def worktrees(self):
        # Exercise Git's real NUL-separated registry, including a path with spaces.
        (self.root / "git").unlink()
        git = ["git", "-c", "core.hooksPath=/dev/null"]
        def run(*args):
            subprocess.run([*git, *args], cwd=self.root, env=self.env, capture_output=True, check=True)
        run("init")
        run("-c", "user.name=Test", "-c", "user.email=t@example.com",
            "commit", "--allow-empty", "-m", "test")
        first, second = self.root / "first wt", self.root / "second"
        for checkout in (first, second):
            run("worktree", "add", "--detach", str(checkout))
            (checkout / "target").mkdir()
            (checkout / "target/.rushdino-artifact-lock").touch()
            for root in (checkout, checkout / "crates/desktop"):
                profile = root / "target/debug"
                profile.mkdir(parents=True)
                for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
                    (profile / name).touch()
        self.env.update(PRUNE_ROOT_GIB="0", PRUNE_DESKTOP_GIB="0", PRUNE_WORKTREES_GIB="0.000001")
        return first, second

    def test_shared_budget_orders_all_worktrees_without_touching_main(self):
        first, second = self.worktrees()
        newer = self.unit(4, first)
        latest = self.unit(5, first)
        old = self.unit(1, second / "crates/desktop")
        self.unit(3, second / "crates/desktop")
        # Four targets of 1 MiB. Each fits alone, together they exceed 3 MiB.
        self.stub("du", "echo 1024")
        limits = dict(PRUNE_WORKTREES_GIB="0.003", PRUNE_WORKTREES_LOW_GIB="0.002")
        preview = self.invoke("stale", "--dry-run", **limits)
        self.assertIn("would remove 2", preview.stdout)
        self.assertTrue(old.exists() and newer.exists())
        self.invoke("stale", PRUNE_WORKTREES_GIB="0.00390624", PRUNE_WORKTREES_LOW_GIB="0.00390623")
        self.assertFalse(old.exists())
        self.assertTrue(newer.exists() and latest.exists() and self.old.exists())

    def test_busy_peer_defers_only_that_checkout(self):
        first, second = self.worktrees()
        busy = self.unit(1, first / "crates/desktop")
        self.unit(2, first / "crates/desktop")
        idle = self.unit(3, second)
        self.unit(4, second)
        with (first / "target/.rushdino-artifact-lock").open() as fd:
            fcntl.flock(fd, fcntl.LOCK_EX)
            result = self.invoke("auto")
        self.assertIn("busy", result.stderr)
        self.assertTrue(busy.exists())
        self.assertFalse(idle.exists())
        self.invoke("auto")
        self.assertFalse(busy.exists())

    def test_open_file_does_not_block_idle_peer(self):
        first, second = self.worktrees()
        busy = self.unit(1, first)
        self.unit(2, first)
        idle = self.unit(3, second)
        self.unit(4, second)
        self.stub("lsof", f"echo 'n{next((busy / 'out').glob('*.rlib'))}'")
        self.invoke("stale")
        self.assertTrue(busy.exists())
        self.assertFalse(idle.exists())

    def test_disabled_pool_and_missing_peer_lock(self):
        first, second = self.worktrees()
        unknown = self.unit(1, first)
        self.unit(2, first)
        idle = self.unit(3, second)
        self.unit(4, second)
        self.invoke("stale", PRUNE_WORKTREES_GIB="0")
        self.assertTrue(idle.exists() and unknown.exists())
        (first / "target/debug/.cargo-build-lock").unlink()
        self.invoke("stale")
        self.assertTrue(unknown.exists())
        self.assertFalse(idle.exists())

    def test_linked_caller_never_prunes_primary_or_redirected_peer(self):
        first, second = self.worktrees()
        old = self.unit(1, first)
        self.unit(2, first)
        (second / "target").rename(second / "moved")
        (second / "target").symlink_to(self.root / "target")
        env = dict(self.env, PRUNE_ROOT_GIB="0.000001")
        subprocess.run(["bash", str(SCRIPT), "stale"], cwd=first, env=env,
                       check=True, capture_output=True, timeout=10)
        self.assertFalse(old.exists())
        self.assertTrue(self.old.exists())

    def test_preview_thresholds_and_hourly_auto(self):
        old = self.unit(3, self.desktop)
        newest = self.unit(4, self.desktop)
        result = self.invoke("stale", "--dry-run")
        self.assertEqual(result.stdout.count("would remove 1"), 2, result)
        self.assertTrue(self.old.exists() and old.exists())
        self.invoke("auto", PRUNE_ROOT_GIB="10")
        self.assertTrue(self.old.exists())
        self.assertFalse(old.exists())
        self.assertTrue(newest.exists())
        self.invoke("auto")
        self.assertTrue(self.old.exists())
        marker = self.root / "target/.rushdino-prune-time"
        os.utime(marker, (0, 0))
        self.invoke("auto")
        self.assertFalse(self.old.exists())
        self.assertTrue(self.new.exists())

    def test_dependency_closure_variants_and_age(self):
        dependency = self.unit(3, deps=[1], features='["test"]')
        self.unit(4, deps=[3], kind="test-lib")
        self.unit(5, features='["test"]')
        recent = self.unit(6)
        newest = self.unit(7)
        os.utime(next((recent / "out").glob("*.rlib")), None)
        self.invoke("stale")
        self.assertTrue(self.old.exists())
        self.assertTrue(dependency.exists())
        self.assertFalse(self.new.exists())
        self.assertTrue(recent.exists() and newest.exists())

    def test_process_and_lock_guards(self):
        for name in (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"):
            with (self.root / "target/debug" / name).open() as fd:
                fcntl.flock(fd, fcntl.LOCK_EX)
                self.invoke("auto")
            self.assertTrue(self.old.exists())
        for cmd in ["exit 1", f"echo n{next((self.old / 'out').glob('*.rlib'))}"]:
            self.stub("lsof", cmd)
            self.invoke("auto")
            self.assertTrue(self.old.exists())
        self.stub("lsof", "echo n/elsewhere/target/debug/build/other")
        self.invoke("auto")
        self.assertFalse(self.old.exists())

    def test_unknown_or_shared_outputs_keep_the_entire_unit(self):
        extra = self.old / "out/notes.txt"
        extra.write_text("keep")
        os.utime(extra, (1, 1))
        self.invoke("stale")
        self.assertTrue(self.old.exists())
        extra.unlink()
        extra.symlink_to(self.new)
        self.invoke("stale")
        self.assertTrue(self.old.exists())
        extra.unlink()
        os.link(next((self.old / "out").glob("*.rlib")), self.root / "link")
        self.invoke("stale")
        self.assertTrue(self.old.exists())

    def test_invalid_or_foreign_successor_cannot_displace_good_build(self):
        stamp = self.new / "fingerprint/lib-app"
        stamp.write_text("")
        self.invoke("stale")
        self.assertTrue(self.old.exists())
        stamp.write_text("a" * 16)
        next((self.new / "out").glob("*.d")).write_text("out: other/lib.rs")
        self.invoke("stale")
        self.assertTrue(self.old.exists())

    def test_hook_respects_disable_and_keeps_latest_on_lockfile_change(self):
        self.invoke("hook", "post-merge", PRUNE_STALE_DAYS="0.0")
        self.assertTrue(self.old.exists())
        self.invoke("hook", "post-merge")
        self.assertFalse(self.old.exists())
        self.assertTrue(self.new.exists())

    def test_published_library_and_failed_process_probe_are_protected(self):
        published = self.root / "target/debug/libapp.rlib"
        published.write_text("data")
        self.invoke("stale")
        self.assertTrue(self.old.exists())
        published.unlink()
        self.stub("lsof", "exit 1")
        self.invoke("stale")
        self.assertTrue(self.old.exists())

    def test_release_only_keeps_latest_and_published(self):
        profile = self.root / "target/release"
        self.new.parent.parent.parent.rename(profile)
        published = profile / "libapp.rlib"
        published.write_text("data")
        self.invoke("stale")
        package = profile / "build/app"
        self.assertTrue((package / self.old.name).exists())
        published.unlink()
        self.invoke("stale")
        self.assertFalse((package / self.old.name).exists())
        self.assertTrue((package / self.new.name).exists())

    def test_invalidated_build_and_object_remnants_never_replace_latest(self):
        (self.new / "fingerprint/lib-app").write_text("")
        os.utime(self.new / "fingerprint/lib-app", (2, 2))
        fragment = self.unit(3)
        next((fragment / "out").glob("*.rlib")).unlink()
        obj = fragment / "out" / f"app-{fragment.name}.crate.rcgu.o"
        obj.write_text("leftover")
        os.utime(obj, (3, 3))
        result = self.invoke("stale")
        self.assertIn("2 orphan", result.stdout)
        self.assertTrue(self.old.exists())
        self.assertFalse(fragment.exists() or self.new.exists())

    def test_stop_at_low_watermark_removes_consumers_before_dependencies(self):
        consumer = self.unit(3, deps=[1], features='["extra"]')
        self.unit(4, features='["extra"]')
        self.stub("du", "echo 1048577")
        self.invoke("stale", PRUNE_ROOT_GIB="1", PRUNE_ROOT_LOW_GIB="0.9999999")
        self.assertFalse(consumer.exists())
        self.assertTrue(self.old.exists() and self.new.exists())

    def test_retry_reacquires_lease_and_finishes_after_unlock(self):
        log = self.root / "target/.rushdino-prune-retry.log"
        with (self.root / "target/debug/.cargo-build-lock").open() as fd:
            fcntl.flock(fd, fcntl.LOCK_EX)
            self.invoke("auto", PRUNE_RETRY_SECONDS="0.1")
            self.assertTrue(log.is_file())
            second = self.invoke("auto", PRUNE_RETRY_SECONDS="0.1")
            self.assertNotIn("retry in ", second.stderr)
            self.assertTrue(self.old.exists())
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline and "removed 1 units" not in log.read_text():
            time.sleep(0.1)
        self.assertIn("removed 1 units", log.read_text())
        self.assertFalse(self.old.exists())
        self.assertTrue(self.new.exists())

    def test_hook_defers_when_managed_build_holds_lease(self):
        with (self.root / "target/.rushdino-artifact-lock").open("w") as fd:
            fcntl.flock(fd, fcntl.LOCK_EX)
            result = self.invoke("hook", "post-merge", PRUNE_RETRY_SECONDS="0.2")
            self.assertIn("retry in ", result.stderr)
            self.assertTrue(self.old.exists())
        deadline = time.monotonic() + 12
        while self.old.exists() and time.monotonic() < deadline:
            time.sleep(0.1)
        self.assertFalse(self.old.exists())
        self.assertTrue(self.new.exists())

    def test_combined_startup_checks_each_workspace_only_after_its_build(self):
        old = self.unit(3, self.desktop)
        self.unit(4, self.desktop)
        self.invoke("auto", RUSHDINO_PRUNE_WORKSPACE="root")
        self.assertFalse(self.old.exists())
        self.assertTrue(old.exists())
        self.assertFalse((self.desktop / "target/.rushdino-prune-time").exists())
        self.invoke("auto", RUSHDINO_PRUNE_WORKSPACE="desktop")
        self.assertFalse(old.exists())

    def test_invalid_watermarks_keep_everything(self):
        result = self.invoke("auto", PRUNE_ROOT_LOW_GIB="2")
        self.assertIn("PRUNE_ROOT_LOW_GIB", result.stderr)
        self.assertTrue(self.old.exists())
        self.assertFalse((self.root / "target/.rushdino-prune-time").exists())
