import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile

try:
    import yaml
except ImportError:  # pragma: no cover - optional on minimal CI images
    yaml = None


ROOT = Path(__file__).resolve().parents[2]
PACKAGE_SCRIPT = ROOT / "scripts" / "package-desktop.sh"
RELEASE_SCRIPT = ROOT / "scripts" / "release.sh"
RELEASE_WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"
CI_WORKFLOW = ROOT / ".github" / "workflows" / "ci.yml"


# macOS tools for the disk image: ditto copies a bundle or zips it, hdiutil records the staged
# folder instead of making an image.
MAC_TOOL = r'''
import json, os, shutil, sys, zipfile
from pathlib import Path
name, args = Path(sys.argv[0]).name, sys.argv[1:]
if name == "ditto" and args[0] == "-c":
    source, archive = Path(args[-2]), Path(args[-1])
    with zipfile.ZipFile(archive, "w") as zf:
        for path in sorted(source.rglob("*")):
            zf.write(path, path.relative_to(source.parent).as_posix())
elif name == "ditto":
    shutil.copytree(args[0], args[1], symlinks=True)
elif name == "hdiutil" and args[0] == "create":
    stage = Path(args[args.index("-srcfolder") + 1])
    staged = sorted(p.relative_to(stage).as_posix() + (" -> " + os.readlink(p) if p.is_symlink() else "")
                    for p in stage.rglob("*") if p.is_symlink() or p.is_file())
    Path(args[-1]).write_text(json.dumps(staged))
'''


def assert_sha256_file(test: unittest.TestCase, artifact: Path) -> None:
    sha_file = artifact.with_name(artifact.name + ".sha256")
    test.assertTrue(sha_file.is_file(), f"Missing checksum file {sha_file}")
    content = sha_file.read_text(encoding="ascii")
    expected_digest = hashlib.sha256(artifact.read_bytes()).hexdigest()
    test.assertEqual(content, f"{expected_digest}  {artifact.name}\n")
    test.assertRegex(expected_digest, r"^[0-9a-f]{64}$")


class PackageDesktopTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.out_dir = self.root / "dist"
        self.out_dir.mkdir()
        self.stub_bin = self.root / "RushDino"
        self.stub_bin.write_bytes(b"#!/bin/sh\necho RushDino\n")
        self.stub_bin.chmod(0o755)
        self.stub_server = self.root / "rushdino-server-stub"
        self.stub_server.write_bytes(b"#!/bin/sh\necho rushdino\n")
        self.stub_server.chmod(0o755)

    def tearDown(self):
        self.tmp.cleanup()

    def _package(self, target: str, version: str = "9.8.7", server: bool = False, extra=(), env=None):
        cmd = [
            "bash",
            str(PACKAGE_SCRIPT),
            "--target",
            target,
            "--binary",
            str(self.stub_bin),
            "--output-dir",
            str(self.out_dir),
            "--version",
            version,
            "--skip-codesign",
        ]
        if server:
            cmd += ["--server-binary", str(self.stub_server)]
        cmd += list(extra)
        return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=30, env=env)

    def _run_package(self, target: str, version: str = "9.8.7", server: bool = False) -> Path:
        res = self._package(target, version, server)
        self.assertEqual(res.returncode, 0, res.stderr + res.stdout)
        names = {
            "aarch64-apple-darwin": ("rushdino-desktop-macos-aarch64.zip", "RushDino-Mac-Apple-Silicon.zip"),
            "x86_64-apple-darwin": ("rushdino-desktop-macos-x86_64.zip", "RushDino-Mac-Intel.zip"),
            "x86_64-unknown-linux-gnu": ("rushdino-desktop-linux-x86_64.tar.gz", "RushDino-Linux-x64.tar.gz"),
            "x86_64-pc-windows-msvc": ("rushdino-desktop-windows-x86_64.exe", "RushDino-Windows-x64.exe"),
        }
        compatibility, friendly = (self.out_dir / name for name in names[target])
        self.assertEqual(compatibility.read_bytes(), friendly.read_bytes())
        assert_sha256_file(self, friendly)
        return self.out_dir

    def test_macos_targets_produce_client_only_app_zip(self):
        cases = [
            ("aarch64-apple-darwin", "rushdino-desktop-macos-aarch64.zip"),
            ("x86_64-apple-darwin", "rushdino-desktop-macos-x86_64.zip"),
        ]
        for target, filename in cases:
            with self.subTest(target=target):
                artifact = self._run_package(target, version="1.2.3") / filename
                self.assertTrue(artifact.is_file())
                assert_sha256_file(self, artifact)

                with zipfile.ZipFile(artifact, "r") as zf:
                    names = set(zf.namelist())
                    self.assertIn("RushDino.app/Contents/MacOS/RushDino", names)
                    self.assertIn("RushDino.app/Contents/Resources/AppIcon.icns", names)
                    self.assertIn("RushDino.app/Contents/Info.plist", names)

                    name = "RushDino.app/Contents/MacOS/RushDino"
                    mode = (zf.getinfo(name).external_attr >> 16) & 0o777
                    self.assertTrue(mode & stat.S_IXUSR)
                    self.assertNotIn("RushDino.app/Contents/Resources/rushdino", names)

                    plist_data = plistlib.loads(zf.read("RushDino.app/Contents/Info.plist"))
                    self.assertEqual(plist_data["CFBundleShortVersionString"], "1.2.3")
                    self.assertEqual(plist_data["CFBundleExecutable"], "RushDino")

    def test_macos_rejects_server_binary(self):
        res = self._package("aarch64-apple-darwin", server=True)
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("--server-binary is not supported", res.stderr)

    def test_macos_dmg_holds_the_same_app_beside_an_applications_link(self):
        tools = self.root / "tools"
        tools.mkdir()
        for name in ("ditto", "hdiutil"):
            (tools / name).write_text(f"#!{sys.executable}\n" + MAC_TOOL)
            (tools / name).chmod(0o755)
        env = {**os.environ, "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}"}
        res = self._package("x86_64-apple-darwin", extra=["--dmg"], env=env)
        self.assertEqual(res.returncode, 0, res.stderr + res.stdout)

        dmg = self.out_dir / "rushdino-desktop-macos-x86_64.dmg"
        assert_sha256_file(self, dmg)
        friendly_dmg = self.out_dir / "RushDino-Mac-Intel.dmg"
        self.assertEqual(dmg.read_bytes(), friendly_dmg.read_bytes())
        assert_sha256_file(self, friendly_dmg)
        friendly_zip = self.out_dir / "RushDino-Mac-Intel.zip"
        self.assertEqual((self.out_dir / "rushdino-desktop-macos-x86_64.zip").read_bytes(), friendly_zip.read_bytes())
        assert_sha256_file(self, friendly_zip)
        assert_sha256_file(self, self.out_dir / "rushdino-desktop-macos-x86_64.zip")
        self.assertEqual(json.loads(dmg.read_text()), [
            "Applications -> /Applications",
            "RushDino.app/Contents/Info.plist",
            "RushDino.app/Contents/MacOS/RushDino",
            "RushDino.app/Contents/Resources/AppIcon.icns",
        ])

    def test_dmg_is_only_for_macos_targets(self):
        for target in ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"):
            with self.subTest(target=target):
                res = self._package(target, extra=["--dmg"])
                self.assertNotEqual(res.returncode, 0)
                self.assertIn("--dmg is only for macOS targets", res.stderr)
                self.assertEqual(list(self.out_dir.iterdir()), [])

    def test_linux_target_produces_executable_tar_gz_with_the_server_beside_the_app(self):
        artifact = (
            self._run_package("x86_64-unknown-linux-gnu", server=True)
            / "rushdino-desktop-linux-x86_64.tar.gz"
        )
        self.assertTrue(artifact.is_file())
        assert_sha256_file(self, artifact)

        with tarfile.open(artifact, "r:gz") as tf:
            members = {m.name: m for m in tf.getmembers()}
            self.assertEqual(set(members), {"RushDino", "rushdino"})
            self.assertTrue(members["RushDino"].mode & stat.S_IXUSR)
            self.assertTrue(members["rushdino"].mode & stat.S_IXUSR)

    def test_windows_target_refuses_a_server_binary(self):
        res = self._package("x86_64-pc-windows-msvc", server=True)
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("--server-binary is not supported", res.stderr)

    def test_windows_target_produces_exe_and_sha256(self):
        artifact = self._run_package("x86_64-pc-windows-msvc") / "rushdino-desktop-windows-x86_64.exe"
        self.assertTrue(artifact.is_file())
        self.assertEqual(artifact.read_bytes(), self.stub_bin.read_bytes())
        assert_sha256_file(self, artifact)


class ReleaseVersionSyncTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name) / "repo"
        (self.repo / "crates" / "desktop" / "src").mkdir(parents=True)
        (self.repo / "crates" / "desktop" / "assets" / "macos").mkdir(parents=True)

        (self.repo / "Cargo.toml").write_text(
            '[workspace]\nmembers = []\nexclude = ["crates/desktop"]\n\n[workspace.package]\nversion = "0.1.3"\n',
            encoding="utf-8",
        )
        (self.repo / "crates" / "desktop" / "Cargo.toml").write_text(
            '[workspace]\n\n[package]\nname = "rushdino-desktop"\nversion = "0.1.3"\nedition = "2024"\n',
            encoding="utf-8",
        )
        (self.repo / "crates" / "desktop" / "src" / "main.rs").write_text(
            "fn main() {}\n", encoding="utf-8"
        )
        plist = self.repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist"
        plist.write_bytes(plistlib.dumps({"CFBundleShortVersionString": "0.1.3"}))
        gen = subprocess.run(
            ["cargo", "generate-lockfile", "--offline"],
            cwd=self.repo / "crates" / "desktop",
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(gen.returncode, 0, gen.stderr + gen.stdout)

    def tearDown(self):
        self.tmp.cleanup()

    def test_updates_workspace_and_desktop_versions_together(self):
        script = f"""
set -euo pipefail
source "{RELEASE_SCRIPT}"
trap 'cleanup_release_state $?' EXIT
update_workspace_version "{self.repo}/Cargo.toml" "0.2.0"
update_desktop_version "{self.repo}" "0.2.0"
"""
        res = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=20)
        self.assertEqual(res.returncode, 0, res.stderr + res.stdout)

        self.assertIn('version = "0.2.0"', (self.repo / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn(
            'version = "0.2.0"',
            (self.repo / "crates" / "desktop" / "Cargo.toml").read_text(encoding="utf-8"),
        )
        plist_data = plistlib.loads(
            (self.repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist").read_bytes()
        )
        self.assertEqual(plist_data["CFBundleShortVersionString"], "0.2.0")
        lock_text = (self.repo / "crates" / "desktop" / "Cargo.lock").read_text(encoding="utf-8")
        self.assertIn('name = "rushdino-desktop"\nversion = "0.2.0"', lock_text)

    def test_rolls_back_all_version_files_on_failure(self):
        script = f"""
set -euo pipefail
source "{RELEASE_SCRIPT}"
trap 'cleanup_release_state $?' EXIT
update_workspace_version "{self.repo}/Cargo.toml" "0.2.0"
update_desktop_version "{self.repo}" "0.2.0"
false
"""
        res = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=20)
        self.assertNotEqual(res.returncode, 0)

        self.assertIn('version = "0.1.3"', (self.repo / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn(
            'version = "0.1.3"',
            (self.repo / "crates" / "desktop" / "Cargo.toml").read_text(encoding="utf-8"),
        )
        plist_data = plistlib.loads(
            (self.repo / "crates" / "desktop" / "assets" / "macos" / "Info.plist").read_bytes()
        )
        self.assertEqual(plist_data["CFBundleShortVersionString"], "0.1.3")
        lock_text = (self.repo / "crates" / "desktop" / "Cargo.lock").read_text(encoding="utf-8")
        self.assertIn('name = "rushdino-desktop"\nversion = "0.1.3"', lock_text)


class WorkflowSecurityAndStructureTests(unittest.TestCase):
    def test_release_gate_is_linux_only_and_runs_before_merge(self):
        if yaml is None:
            self.skipTest("PyYAML is required to validate GitHub Actions")
        release = yaml.safe_load(RELEASE_WORKFLOW.read_text(encoding="utf-8"))
        ci = yaml.safe_load(CI_WORKFLOW.read_text(encoding="utf-8"))
        self.assertEqual(ci["permissions"], {"contents": "read"})
        self.assertTrue(all(job["runs-on"] == "ubuntu-latest" for job in ci["jobs"].values()))
        trigger = release.get("on", release.get(True))
        self.assertEqual(trigger["pull_request"]["branches"], ["main"])
        self.assertTrue({"opened", "synchronize", "reopened", "edited"} <= set(trigger["pull_request"]["types"]))
        self.assertNotIn("closed", trigger["pull_request"]["types"])
        self.assertEqual(release["permissions"], {"contents": "read"})
        self.assertEqual(set(release["jobs"]), {"verify"})
        job = release["jobs"]["verify"]
        self.assertEqual(job["runs-on"], "ubuntu-latest")
        self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", job["if"])
        self.assertIn("startsWith(github.event.pull_request.title, 'Release v')", job["if"])
        self.assertIn("startsWith(github.event.pull_request.title, '[CRITICAL] Release v')", job["if"])
        commands = "\n".join(step.get("run", "") for step in job["steps"])
        self.assertIn("cargo test --workspace", commands)
        self.assertFalse(any("upload-artifact" in step.get("uses", "") or
                             "action-gh-release" in step.get("uses", "")
                             for step in job["steps"]))


if __name__ == "__main__":
    unittest.main()
