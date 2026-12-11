"""Desktop bundle and notarization script contracts, using disposable checkouts and tool stubs only."""

import json
import hashlib
import os
import platform
import plistlib
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]

# Never signal a real process, build, sign, launch an app or contact Apple.
TOOL = r'''
import json, os, sys
from pathlib import Path
name = Path(sys.argv[0]).name
args = sys.argv[1:]
state = Path(os.environ["PROCESS_STATE"])
def processes():
    return json.loads(state.read_text())
def record(tool, arguments):
    with open(os.environ["TOOL_LOG"], "a") as log:
        log.write(json.dumps([tool, *arguments]) + "\n")
record(name, args)
if name == "python3":
    def kill(pid, sig):
        rows = processes()
        if not any(row[0] == pid for row in rows):
            raise ProcessLookupError(pid)
        if sig:
            record("signal", [pid, sig])
            state.write_text(json.dumps([row for row in rows if row[0] != pid]))
    os.kill = kill
    sys.argv = args
    exec(compile(sys.stdin.read(), "<bundle process guard>", "exec"), {"__name__": "__main__"})
elif name == "ps":
    for pid, parent, uid, executable in processes():
        print(pid, parent, uid, executable)
elif name == "cargo" and args[0] == "metadata":
    target = Path(os.environ["RUST_TARGET"])
    if Path.cwd().name == "desktop":
        target = target / "desktop"
    print(json.dumps({"target_directory": os.environ.get("CARGO_TARGET_DIR", str(target))}))
elif name == "cargo" and args[0] == "build":
    desktop = Path.cwd().name == "desktop"
    target = Path(os.environ.get("CARGO_TARGET_DIR", os.environ["RUST_TARGET"]))
    if desktop and "CARGO_TARGET_DIR" not in os.environ:
        target = target / "desktop"
    target = target / ("release" if "--release" in args else "debug")
    target.mkdir(parents=True, exist_ok=True)
    (target / ("RushDino" if desktop else "rushdino")).write_text("stub desktop" if desktop else "stub server")
elif name == "plutil":
    print(json.load(sys.stdin)["target_directory"])
elif name == "ditto":
    Path(args[-1]).write_text("stub archive")
elif name == "iconutil":
    Path(args[args.index("-o") + 1]).write_text("stub icns")
elif name == "hdiutil" and args[0] == "create":
    # The image records what was staged for it: names, with link targets for links.
    source = Path(args[args.index("-srcfolder") + 1])
    staged = {p.name: os.readlink(p) if p.is_symlink() else p.read_text() for p in source.iterdir()}
    Path(args[-1]).write_text(json.dumps(staged, sort_keys=True))
elif name == "mktemp":
    import tempfile
    print(tempfile.mkdtemp(dir=os.environ["HOME"]))
elif name == "pgrep":
    sys.exit(0 if processes() else 1)
'''


class DesktopBundleTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="desktop scripts ")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.tools = self.root / "tools"
        self.tools.mkdir()
        self.log = self.root / "tools.jsonl"
        self.state = self.root / "processes.json"
        self.state.write_text("[]")
        self.dist = self.root / "custom dist"
        self.app = self.dist / "RushDino.app"
        self.other = self.root / "other checkout/dist/RushDino.app"
        for name in ("cargo", "codesign", "xcrun", "spctl", "ditto", "open", "hdiutil",
                     "ps", "python3", "plutil", "PlistBuddy", "mktemp", "sips", "iconutil"):
            self.write(self.tools / name, f"#!{sys.executable}\n" + TOOL, executable=True)
        for name in ("sign-and-notarize.sh", "build-and-run.sh", "make-dmg.sh",
                     "build-mac-installer.sh"):
            source = (ROOT / "scripts" / name).read_text()
            source = source.replace("/tmp/${APP_NAME}-notarize.zip", str(self.root / "${APP_NAME}-notarize.zip"))
            # Absolute macOS tools must also stay behind the stub boundary.
            for tool in ("open", "ditto", "plutil"):
                source = source.replace(f"/usr/bin/{tool}", str(self.tools / tool))
            source = source.replace("/usr/libexec/PlistBuddy", str(self.tools / "PlistBuddy"))
            # Quote absolute stub paths (the fixture intentionally contains spaces).
            for tool in ("open", "ditto", "plutil", "PlistBuddy"):
                source = source.replace(str(self.tools / tool), f'"{self.tools / tool}"')
            self.write(self.root / "scripts" / name, source, executable=True)
        self.write(self.root / "Cargo.toml", '[package]\nversion = "1.2.3"\n')
        self.write(self.root / "crates/desktop/bundle/RushDino.entitlements", "entitlements")
        self.write(self.root / "crates/desktop/bundle/AppIcon.png", "icon")
        self.plist(self.root / "crates/desktop/bundle/Info.plist")
        self.target = self.root / "target"
        self.write(self.dist / ".AppIcon.icns", "cached icon")
        self.env = {
            "PATH": f"{self.tools}:/usr/bin:/bin", "HOME": str(self.root),
            "TOOL_LOG": str(self.log), "PROCESS_STATE": str(self.state),
            "RUST_TARGET": str(self.target),
            "RUSHDINO_DIST_DIR": str(self.dist),
            "APPLE_SIGNING_IDENTITY": "test identity", "APPLE_NOTARY_PROFILE": "test profile",
        }

    def write(self, path, text, executable=False):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        if executable:
            path.chmod(0o755)

    def plist(self, path):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(plistlib.dumps({"CFBundleIdentifier": "ai.rushdino.desktop"}))

    def running_apps(self, target=True):
        rows = []
        for bundle, pid in ((self.app, 91001), (self.other, 92001)):
            self.plist(bundle / "Contents/Info.plist")
            self.write(bundle / "keep.txt", "existing bundle")
            if bundle == self.app and not target:
                continue
            rows.extend([
                [pid, 1, os.getuid(), str(bundle / "Contents/MacOS/RushDino")],
                [pid + 1, pid, os.getuid(), str(bundle / "Contents/Resources/rushdino")],
                # A child outside the known bundled server is not owned by the builder.
                [pid + 2, pid, os.getuid(), str(self.root / "unrelated-helper")],
            ])
        self.state.write_text(json.dumps(rows))
        return rows

    def run_script(self, *args, script="build-and-run.sh"):
        return subprocess.run(
            ["/bin/bash", str(self.root / "scripts" / script), *args],
            cwd=self.root, env=self.env, capture_output=True, text=True, timeout=15,
        )

    def calls(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()] if self.log.exists() else []

    def test_malformed_arguments_are_rejected_before_any_effects(self):
        before = self.running_apps()
        for script, args in (("build-and-run.sh", ["unknown"]),
                             ("build-and-run.sh", ["build", "unexpected"]),
                             ("build-and-run.sh", [""]),
                             ("build-and-run.sh", ["--macos"]),
                             ("sign-and-notarize.sh", ["unexpected"]),
                             ("build-mac-installer.sh", ["unexpected"]),
                             ("make-dmg.sh", ["--app"]),
                             ("make-dmg.sh", ["--app", str(self.app), "--unknown"])):
            with self.subTest(script=script, args=args):
                self.log.unlink(missing_ok=True)
                result = self.run_script(*args, script=script)
                self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                self.assertEqual(self.calls(), [])
                self.assertEqual(json.loads(self.state.read_text()), before)
                self.assertTrue((self.app / "keep.txt").exists())

    def test_non_launch_modes_refuse_running_target_without_replacement_or_signals(self):
        before = self.running_apps()
        for mode in ("build", "release"):
            with self.subTest(mode=mode):
                self.log.unlink(missing_ok=True)
                result = self.run_script(mode)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("running", result.stderr.lower())
                self.assertEqual(json.loads(self.state.read_text()), before)
                self.assertTrue((self.app / "keep.txt").exists())
                self.assertFalse(any(call[0] in ("cargo", "signal") for call in self.calls()))

    def test_non_launch_modes_preserve_other_checkout_and_stay_local_with_credentials(self):
        before = self.running_apps(target=False)
        for mode in ("build", "release"):
            with self.subTest(mode=mode):
                self.log.unlink(missing_ok=True)
                result = self.run_script(mode)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(json.loads(self.state.read_text()), before)
                self.assertTrue((self.other / "keep.txt").exists())
                self.assertEqual((self.app / "Contents/MacOS/RushDino").read_text(), "stub desktop")
                self.assertEqual((self.app / "Contents/Resources/rushdino").read_text(), "stub server")
                calls = self.calls()
                release = ["--release"] if mode == "release" else []
                self.assertIn(["cargo", "build", *release, "-p", "rushdino-cli"], calls)
                self.assertIn(["cargo", "build", *release], calls)
                self.assertFalse(any(call[0] in ("xcrun", "ditto", "spctl", "signal", "open") for call in calls))
                signatures = [call for call in calls if call[0] == "codesign"]
                self.assertTrue(signatures)
                self.assertTrue(all(call[call.index("--sign") + 1] == "-" for call in signatures))

    def test_shared_cargo_target_keeps_both_release_binaries(self):
        self.env["CARGO_TARGET_DIR"] = str(self.target)
        result = self.run_script("release")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((self.target / "release/rushdino").read_text(), "stub server")
        self.assertEqual((self.app / "Contents/Resources/rushdino").read_text(), "stub server")
        self.assertEqual((self.app / "Contents/MacOS/RushDino").read_text(), "stub desktop")

    def test_launch_modes_stop_only_exact_bundle_and_its_known_child(self):
        for mode in (None, "run"):
            with self.subTest(mode=mode):
                before = self.running_apps()
                self.log.unlink(missing_ok=True)
                result = self.run_script(*([] if mode is None else [mode]))
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(json.loads(self.state.read_text()), [row for row in before if row[0] not in (91001, 91002)])
                self.assertTrue((self.other / "keep.txt").exists())
                self.assertIn(["open", "-n", str(self.app)], self.calls())

    def test_explicit_notarization_uses_configured_dist_not_default(self):
        self.plist(self.app / "Contents/Info.plist")
        self.write(self.root / "dist/RushDino.app/keep.txt", "default bundle")
        result = self.run_script(script="sign-and-notarize.sh")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = self.calls()
        self.assertIn(["xcrun", "stapler", "staple", str(self.app)], calls)
        self.assertTrue(any(call[:3] == ["xcrun", "notarytool", "submit"] for call in calls))
        self.assertTrue(any(call[0] == "ditto" and call[-2] == str(self.app) for call in calls))
        self.assertEqual((self.root / "dist/RushDino.app/keep.txt").read_text(), "default bundle")

        self.env["RUSHDINO_DIST_DIR"] = str(self.root / "missing dist")
        self.log.unlink()
        result = self.run_script(script="sign-and-notarize.sh")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("app not found", result.stderr)
        self.assertEqual(self.calls(), [])

    def installer(self):
        return self.dist / f"RushDino-1.2.3-{platform.machine()}.dmg"

    def assert_installer(self, staged_app_text):
        dmg = self.installer()
        self.assertEqual(
            json.loads(dmg.read_text()),
            {"Applications": "/Applications", "RushDino.app": staged_app_text},
        )
        digest = hashlib.sha256(dmg.read_bytes()).hexdigest()
        self.assertEqual(dmg.with_name(dmg.name + ".sha256").read_text(), f"{digest}  {dmg.name}\n")
        return dmg

    def test_installer_without_credentials_is_ad_hoc_and_leaves_the_everyday_app(self):
        del self.env["APPLE_SIGNING_IDENTITY"], self.env["APPLE_NOTARY_PROFILE"]
        self.running_apps()  # the everyday dist/RushDino.app is open while the installer builds
        result = self.run_script(script="build-mac-installer.sh")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        dmg = self.assert_installer("stub archive")
        self.assertIn(str(dmg), result.stdout)
        self.assertIn("Open Anyway", result.stdout)

        calls = self.calls()
        self.assertIn(["cargo", "build", "--release", "-p", "rushdino-cli"], calls)
        self.assertIn(["cargo", "build", "--release"], calls)
        self.assertFalse(any(call[0] in ("xcrun", "spctl", "signal", "open") for call in calls))
        signatures = [call for call in calls if call[0] == "codesign" and "--sign" in call]
        self.assertTrue(signatures)
        self.assertTrue(all(call[call.index("--sign") + 1] == "-" for call in signatures))
        # The app is built, checked and imaged in a temporary folder that is gone afterwards.
        verify = next(call for call in calls if call[:2] == ["codesign", "--verify"])
        staged_app = Path(verify[-1])
        self.assertEqual(staged_app.name, "RushDino.app")
        self.assertNotEqual(staged_app, self.app)
        self.assertFalse(staged_app.parent.exists())
        copy = next(call for call in calls if call[0] == "ditto" and call[1] == str(staged_app))
        self.assertEqual(Path(copy[2]).name, "RushDino.app")
        self.assertNotEqual(Path(copy[2]).parent, staged_app.parent)
        self.assertEqual((self.app / "keep.txt").read_text(), "existing bundle")
        create = next(call for call in calls if call[:2] == ["hdiutil", "create"])
        self.assertEqual(create[create.index("-volname") + 1], "RushDino")
        self.assertIn(["hdiutil", "verify", str(dmg)], calls)

    def test_installer_with_credentials_notarizes_the_app_then_the_image(self):
        result = self.run_script(script="build-mac-installer.sh")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        dmg = self.assert_installer("stub archive")
        self.assertIn("notarized", result.stdout)

        calls = self.calls()
        submits = [call for call in calls if call[:3] == ["xcrun", "notarytool", "submit"]]
        self.assertEqual(len(submits), 2, submits)
        self.assertTrue(submits[0][3].endswith("RushDino-notarize.zip"))
        self.assertEqual(submits[1], ["xcrun", "notarytool", "submit", str(dmg),
                                      "--keychain-profile", "test profile", "--wait"])
        self.assertIn(["codesign", "--force", "--timestamp", "--sign", "test identity", str(dmg)], calls)
        self.assertIn(["xcrun", "stapler", "staple", str(dmg)], calls)
        app_signatures = [call for call in calls if call[0] == "codesign" and "test identity" in call
                          and call[-1].endswith("RushDino.app")]
        self.assertTrue(app_signatures)
        # The image is signed only after the app inside it.
        self.assertLess(calls.index(app_signatures[-1]), calls.index(
            ["codesign", "--force", "--timestamp", "--sign", "test identity", str(dmg)]))

    def test_installer_refuses_half_credentials_before_building(self):
        for missing in ("APPLE_SIGNING_IDENTITY", "APPLE_NOTARY_PROFILE"):
            with self.subTest(missing=missing):
                env = dict(self.env)
                self.env[missing] = ""
                self.log.unlink(missing_ok=True)
                result = self.run_script(script="build-mac-installer.sh")
                self.env = env
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("APPLE_SIGNING_IDENTITY and APPLE_NOTARY_PROFILE", result.stderr)
                self.assertEqual(self.calls(), [])
                self.assertFalse(self.installer().exists())

    def test_disk_image_refuses_bad_input_before_any_effects(self):
        self.plist(self.app / "Contents/Info.plist")
        out = str(self.root / "out" / "RushDino.dmg")
        for args, message in (
            (["--app", str(self.app), "--output", str(self.root / "RushDino.zip")], "must name a .dmg"),
            (["--app", str(self.root / "missing.app"), "--output", out], "app not found"),
            (["--app", str(self.app), "--output", out, "--sign-identity", "x"], "go together"),
        ):
            with self.subTest(args=args):
                self.log.unlink(missing_ok=True)
                result = self.run_script(*args, script="make-dmg.sh")
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn(message, result.stderr)
                self.assertEqual(self.calls(), [])
                self.assertFalse((self.root / "out").exists())


if __name__ == "__main__":
    unittest.main()
