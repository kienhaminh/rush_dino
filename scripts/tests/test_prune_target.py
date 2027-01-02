"""Unit tests for `scripts/prune-target.sh auto`."""
import fcntl
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

REPO = Path(__file__).resolve().parents[2]
PRUNE = REPO / "scripts/prune-target.sh"


def _make_hash(build_dir: Path, crate: str, digest: str, age_secs: float, size_bytes: int = 4096) -> Path:
    hp = build_dir / crate / digest
    out = hp / "out"
    out.mkdir(parents=True, exist_ok=True)
    blob = out / "lib.rlib"
    blob.write_bytes(b"x" * size_bytes)
    ts = time.time() - age_secs
    os.utime(blob, (ts, ts))
    os.utime(out, (ts, ts))
    os.utime(hp, (ts, ts))
    return hp


def _make_inc(inc_dir: Path, name: str, age_secs: float, size_bytes: int = 2048) -> Path:
    dp = inc_dir / name
    dp.mkdir(parents=True, exist_ok=True)
    blob = dp / "cache.bin"
    blob.write_bytes(b"y" * size_bytes)
    ts = time.time() - age_secs
    os.utime(blob, (ts, ts))
    os.utime(dp, (ts, ts))
    return dp


class PruneTargetAutoTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def run_auto(self, *args, **extra_env):
        env = {
            **os.environ,
            "RUSHDINO_PRUNE_ROOT": str(self.root),
            "RUSHDINO_PRUNE_MIN_INTERVAL": "0",
            "RUSHDINO_PRUNE_KEEP_HASHES": "2",
            "RUSHDINO_PRUNE_RECENT_SECS": "7200",
            "RUSHDINO_PRUNE_INCREMENTAL_SECS": "86400",
        }
        env.pop("RUSHDINO_NO_AUTO_PRUNE", None)
        env.update(extra_env)
        return subprocess.run(
            ["bash", str(PRUNE), "auto", *args],
            cwd=REPO,
            env=env,
            capture_output=True,
            text=True,
            timeout=15,
        )

    def test_keeps_newest_n_and_recent_hashes_removes_older_dups(self):
        build = self.root / "target/debug/build"
        h_newest = _make_hash(build, "rushdino-server", "h1", age_secs=10000)
        h_second = _make_hash(build, "rushdino-server", "h2", age_secs=20000)
        h_old_dup = _make_hash(build, "rushdino-server", "h3", age_secs=30000)
        # Recent crate with 4 hashes: keep all modified within last 2h.
        r1 = _make_hash(build, "rushdino-agent", "r1", age_secs=100)
        r2 = _make_hash(build, "rushdino-agent", "r2", age_secs=200)
        r3 = _make_hash(build, "rushdino-agent", "r3", age_secs=300)
        r_old = _make_hash(build, "rushdino-agent", "r4", age_secs=10000)

        res = self.run_auto("--target", "root")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertTrue(h_newest.exists())
        self.assertTrue(h_second.exists())
        self.assertFalse(h_old_dup.exists())
        self.assertTrue(r1.exists())
        self.assertTrue(r2.exists())
        self.assertTrue(r3.exists())
        self.assertFalse(r_old.exists())
        self.assertIn("pruned 2 old hashes", res.stdout)

    def test_keeps_single_old_hash_for_third_party_crate(self):
        build = self.root / "crates/desktop/target/debug/build"
        only_hash = _make_hash(build, "cef-dll-sys", "only1", age_secs=500000)

        res = self.run_auto("--target", "desktop")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertTrue(only_hash.exists())

    def test_removes_only_stale_incremental_dirs(self):
        inc = self.root / "target/debug/incremental"
        fresh = _make_inc(inc, "fresh-hash", age_secs=3600)
        stale = _make_inc(inc, "stale-hash", age_secs=90000)

        res = self.run_auto("--target", "root")
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertTrue(fresh.exists())
        self.assertFalse(stale.exists())
        self.assertIn("1 incremental dirs", res.stdout)

    def test_skips_when_cargo_lock_is_held(self):
        build = self.root / "target/debug/build"
        _make_hash(build, "rushdino-server", "h1", age_secs=10000)
        _make_hash(build, "rushdino-server", "h2", age_secs=20000)
        h3 = _make_hash(build, "rushdino-server", "h3", age_secs=30000)

        lock_path = self.root / "target/.cargo-lock"
        with open(lock_path, "w") as lf:
            fcntl.flock(lf.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            res = self.run_auto("--target", "root")
            self.assertEqual(res.returncode, 0, res.stderr)
            self.assertTrue(h3.exists())

        res_after = self.run_auto("--target", "root")
        self.assertEqual(res_after.returncode, 0, res_after.stderr)
        self.assertFalse(h3.exists())

    def test_respects_throttle_stamp_and_opt_out_env(self):
        build = self.root / "target/debug/build"
        _make_hash(build, "rushdino-server", "h1", age_secs=10000)
        _make_hash(build, "rushdino-server", "h2", age_secs=20000)
        h3 = _make_hash(build, "rushdino-server", "h3", age_secs=30000)

        res_off = self.run_auto("--target", "root", RUSHDINO_NO_AUTO_PRUNE="1")
        self.assertEqual(res_off.returncode, 0, res_off.stderr)
        self.assertTrue(h3.exists())

        stamp = self.root / "target/.prune-target.stamp"
        stamp.write_text("")
        res_throttled = self.run_auto("--target", "root", RUSHDINO_PRUNE_MIN_INTERVAL="600")
        self.assertEqual(res_throttled.returncode, 0, res_throttled.stderr)
        self.assertTrue(h3.exists())

        old_ts = time.time() - 700
        os.utime(stamp, (old_ts, old_ts))
        res_unthrottled = self.run_auto("--target", "root", RUSHDINO_PRUNE_MIN_INTERVAL="600")
        self.assertEqual(res_unthrottled.returncode, 0, res_unthrottled.stderr)
        self.assertFalse(h3.exists())

    def test_stale_mode_prunes_without_cargo_sweep(self):
        build = self.root / "target/debug/build"
        newest = _make_hash(build, "rushdino-server", "s1", age_secs=2 * 86400)
        old_dup = _make_hash(build, "rushdino-server", "s2", age_secs=3 * 86400)
        recent_dup = _make_hash(build, "rushdino-server", "s3", age_secs=3600)
        inc = self.root / "target/debug/incremental"
        stale_inc = _make_inc(inc, "stale-inc", age_secs=2 * 86400)
        fresh_inc = _make_inc(inc, "fresh-inc", age_secs=3600)

        env = {
            **os.environ,
            "RUSHDINO_PRUNE_ROOT": str(self.root),
            "PATH": "/usr/bin:/bin",
        }
        res = subprocess.run(
            ["bash", str(PRUNE), "stale", "1"],
            cwd=REPO,
            env=env,
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertTrue(recent_dup.exists())
        self.assertFalse(newest.exists())
        self.assertFalse(old_dup.exists())
        self.assertTrue(fresh_inc.exists())
        self.assertFalse(stale_inc.exists())


if __name__ == "__main__":
    unittest.main()
