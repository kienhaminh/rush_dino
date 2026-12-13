"""Exercise worktree cache reuse with a real, offline Cargo workspace."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HOOK = Path(__file__).resolve().parents[2] / ".rushdino/hooks/worktree-setup"


@unittest.skipUnless(sys.platform == "darwin", "macOS worktree cache")
class WorktreeReuse(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.source = root / "source"
        self.checkout = root / "new checkout"
        self.source.mkdir()
        shutil.copy(HOOK.parents[2] / "rust-toolchain.toml", self.source)
        self.env = {
            **os.environ,
            "RUSHDINO_HOME": str(root / "rushdino-home"),
            "CARGO_HOME": str(root / "cargo-home"),
            "CARGO_NET_OFFLINE": "true",
            "RUSTC_WRAPPER": "",
            "RUSTC_WORKSPACE_WRAPPER": "",
        }
        self.write(
            self.source,
            "Cargo.toml",
            """[workspace]
resolver = "2"
members = ["crates/common", "crates/agent"]
""",
        )
        self.write(
            self.source,
            "crates/common/Cargo.toml",
            """[package]
name = "rushdino-common"
version = "0.1.0"
edition = "2021"
""",
        )
        self.write(
            self.source, "crates/common/src/lib.rs", "pub fn value() -> u32 { 1 }\n"
        )
        self.write(
            self.source,
            "crates/agent/Cargo.toml",
            """[package]
name = "rushdino-agent"
version = "0.1.0"
edition = "2021"
[dependencies]
rushdino-common = { path = "../common" }
""",
        )
        self.write(
            self.source,
            "crates/agent/src/lib.rs",
            """pub fn value() -> u32 { rushdino_common::value() }
#[cfg(test)]
mod tests {
    #[test]
    fn returns_expected_common_value() {
        let expected: u32 = std::env::var("EXPECTED_VALUE").unwrap().parse().unwrap();
        assert_eq!(super::value(), expected);
    }
}
""",
        )
        # Like RushDino's common crate, track a directory from a build script.
        self.write(
            self.source,
            "crates/common/build.rs",
            'fn main() { println!("cargo:rerun-if-changed=data"); }',
        )
        self.write(self.source, "crates/common/data/input", "fixture")
        self.cargo(self.source, "build", "--workspace")
        self.cargo(self.source, "test", "-p", "rushdino-agent", "--lib", "--no-run")

    @staticmethod
    def write(root, name, contents):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents)
        return path

    def cargo(self, cwd, *args, expected=1):
        result = subprocess.run(
            ["cargo", *args, "--offline", "-v"],
            cwd=cwd,
            env={**self.env, "EXPECTED_VALUE": str(expected)},
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def copy_checkout(self):
        shutil.copytree(
            self.source, self.checkout, ignore=shutil.ignore_patterns("target")
        )
        # A new checkout has fresh source timestamps, even when contents match.
        now = time.time_ns()
        for path in self.checkout.rglob("*"):
            if path.is_file():
                os.utime(path, ns=(now, now))

    def seed(self):
        result = subprocess.run(
            [HOOK],
            cwd=self.checkout,
            env={**self.env, "RUSHDINO_WORKTREE_SOURCE": str(self.source)},
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_identical_dependency_is_fresh_despite_checkout_timestamps(self):
        self.copy_checkout()
        self.seed()
        output = self.cargo(self.checkout, "test", "-p", "rushdino-agent", "--lib")
        self.assertIn("Fresh rushdino-common", output)
        self.assertIn("Fresh rushdino-agent", output)
        self.assertIn("test result: ok", output)

    def test_backdated_checkout_change_rebuilds_dependency_and_updates_result(self):
        self.copy_checkout()
        path = self.write(
            self.checkout, "crates/common/src/lib.rs", "pub fn value() -> u32 { 2 }\n"
        )
        old = (
            self.source.joinpath("crates/common/src/lib.rs").stat().st_mtime_ns
            - 60_000_000_000
        )
        os.utime(path, ns=(old, old))
        self.seed()
        output = self.cargo(
            self.checkout, "test", "-p", "rushdino-agent", "--lib", expected=2
        )
        self.assertIn("Compiling rushdino-common", output)
        self.assertIn("test result: ok", output)

    def test_rebuilding_only_dependency_keeps_old_consumer_dirty(self):
        self.write(
            self.source, "crates/common/src/lib.rs", "pub fn value() -> u32 { 2 }\n"
        )
        self.cargo(self.source, "build", "-p", "rushdino-common")
        self.copy_checkout()
        self.seed()
        output = self.cargo(
            self.checkout, "test", "-p", "rushdino-agent", "--lib", expected=2
        )
        self.assertIn("Compiling rushdino-agent", output)

    def test_branch_paths_are_not_reused(self):
        self.write(
            self.source,
            "crates/agent/src/lib.rs",
            'pub const PATH: &str = env!("CARGO_MANIFEST_DIR");',
        )
        self.cargo(self.source, "build", "--workspace")
        self.copy_checkout()
        self.seed()
        output = self.cargo(self.checkout, "build", "--workspace")
        self.assertIn("Compiling rushdino-agent", output)

    def test_source_changed_after_build_cannot_seed_stale_artifact(self):
        path = self.write(
            self.source, "crates/common/src/lib.rs", "pub fn value() -> u32 { 2 }\n"
        )
        old = path.stat().st_mtime_ns - 60_000_000_000
        os.utime(path, ns=(old, old))
        self.copy_checkout()
        self.seed()
        output = self.cargo(
            self.checkout, "test", "-p", "rushdino-agent", "--lib", expected=2
        )
        self.assertIn("Compiling rushdino-common", output)
        self.assertIn("test result: ok", output)


if __name__ == "__main__":
    unittest.main()
