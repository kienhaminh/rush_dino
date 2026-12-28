"""Exercise the actual shell entry point on disposable Cargo 1.100 layouts."""

import fcntl
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "prune-target.sh"


class CargoPrune(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.desktop = self.root / "crates/desktop"
        self.env = dict(PATH=f"{self.root}:/usr/bin:/bin", PRUNE_ROOT_GIB="0.000001",
                        PRUNE_DESKTOP_GIB="0.000001")
        self.stub("git", 'echo "$PWD"')
        self.stub("cargo", """test "$1" = metadata || exit 1
echo '{"workspace_members":["app"],"packages":[{"name":"app","id":"app","targets":[{"src_path":"'"$PWD"'/src/lib.rs"}]}]}'""")
        self.stub("ps", "echo bash")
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

    def test_preview_thresholds_and_daily_auto(self):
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
        for cmd in ["echo /opt/bin/cargo", "echo rustc", "exit 1"]:
            self.stub("ps", cmd)
            self.invoke("auto")
            self.assertTrue(self.old.exists())
        self.stub("ps", "echo bash")
        for cmd in ["exit 1", f"echo n{next((self.old / 'out').glob('*.rlib'))}"]:
            self.stub("lsof", cmd)
            self.invoke("auto")
            self.assertTrue(self.old.exists())
        self.stub("lsof", "echo n/dev/null")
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
        self.stub("git", 'if test "$1" = diff; then exit 1; fi; echo "$PWD"')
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
