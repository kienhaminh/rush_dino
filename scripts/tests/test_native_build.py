"""Native script contracts, using disposable checkouts and external-tool stubs only."""

import json
import os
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
    exec(compile(sys.stdin.read(), "<native process guard>", "exec"), {"__name__": "__main__"})
elif name == "ps":
    for pid, parent, uid, executable in processes():
        print(pid, parent, uid, executable)
elif name == "cargo" and args[0] == "metadata":
    print(json.dumps({"target_directory": os.environ["RUST_TARGET"]}))
elif name == "plutil":
    print(json.load(sys.stdin)["target_directory"])
elif name == "swift" and "--show-bin-path" in args:
    print(os.environ["SWIFT_BIN"])
elif name == "ditto":
    Path(args[-1]).write_text("stub archive")
elif name == "mktemp":
    import tempfile
    print(tempfile.mkdtemp(dir=os.environ["HOME"]))
elif name == "pgrep":
    sys.exit(0 if processes() else 1)
'''


class NativeBuildTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="native scripts ")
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
        for name in ("bun", "cargo", "swift", "install_name_tool", "codesign",
                     "xcrun", "spctl", "ditto", "open", "log", "pgrep", "lldb",
                     "sleep", "ps", "python3", "plutil", "PlistBuddy", "mktemp"):
            self.write(self.tools / name, f"#!{sys.executable}\n" + TOOL, executable=True)
        for name in ("build-macos.sh", "sign-and-notarize.sh", "build-and-run.sh"):
            source = (ROOT / "scripts" / name).read_text()
            source = source.replace("/tmp/${APP_NAME}-notarize.zip", str(self.root / "${APP_NAME}-notarize.zip"))
            # Absolute macOS tools must also stay behind the stub boundary.
            for tool in ("open", "log", "ditto", "plutil"):
                source = source.replace(f"/usr/bin/{tool}", str(self.tools / tool))
            source = source.replace("/usr/libexec/PlistBuddy", str(self.tools / "PlistBuddy"))
            # Quote absolute stub paths (the fixture intentionally contains spaces).
            for tool in ("open", "log", "ditto", "plutil", "PlistBuddy"):
                source = source.replace(str(self.tools / tool), f'"{self.tools / tool}"')
            self.write(self.root / "scripts" / name, source, executable=True)
        self.write(self.root / "Cargo.toml", '[package]\nversion = "1.2.3"\n')
        self.write(self.root / "web/dist-panel/index.html", "panel")
        self.write(self.root / "macos/Resources/RushDino.entitlements", "entitlements")
        self.plist(self.root / "macos/Resources/Info.plist")
        self.swift = self.root / "swift-bin"
        self.write(self.swift / "RushDinoMac", f"#!{sys.executable}\n" + TOOL, executable=True)
        self.write(self.swift / "Lottie.framework/Lottie", "framework")
        self.target = self.root / "target"
        for configuration in ("debug", "release"):
            for binary in ("rushdino-server", "rushdino-supervisor"):
                self.write(self.target / configuration / binary, "stub binary")
        self.write(self.dist / ".AppIcon.icns", "cached icon")
        self.env = {
            "PATH": f"{self.tools}:/usr/bin:/bin", "HOME": str(self.root),
            "TOOL_LOG": str(self.log), "PROCESS_STATE": str(self.state),
            "RUST_TARGET": str(self.target), "SWIFT_BIN": str(self.swift),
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
                [pid + 1, pid, os.getuid(), str(bundle / "Contents/Resources/rushdino-server")],
                # A child outside the known bundled server is not owned by the builder.
                [pid + 2, pid, os.getuid(), str(self.root / "unrelated-helper")],
            ])
        self.state.write_text(json.dumps(rows))
        return rows

    def run_script(self, *args, script="build-macos.sh"):
        return subprocess.run(
            ["/bin/bash", str(self.root / "scripts" / script), *args],
            cwd=self.root, env=self.env, capture_output=True, text=True, timeout=15,
        )

    def calls(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()] if self.log.exists() else []

    def test_malformed_arguments_are_rejected_before_any_effects(self):
        before = self.running_apps()
        for script, args in (("build-macos.sh", ["unknown"]),
                             ("build-macos.sh", ["build", "unexpected"]),
                             ("build-macos.sh", [""]),
                             ("sign-and-notarize.sh", ["unexpected"])):
            with self.subTest(script=script, args=args):
                self.log.unlink(missing_ok=True)
                result = self.run_script(*args, script=script)
                self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                self.assertEqual(self.calls(), [])
                self.assertEqual(json.loads(self.state.read_text()), before)
                self.assertTrue((self.app / "keep.txt").exists())

    def test_non_launch_modes_refuse_running_target_without_replacement_or_signals(self):
        before = self.running_apps()
        for mode in ("build", "--build", "release", "smoke", "--smoke", "openui-smoke", "studio-smoke"):
            with self.subTest(mode=mode):
                self.log.unlink(missing_ok=True)
                result = self.run_script(mode)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("running", result.stderr.lower())
                self.assertEqual(json.loads(self.state.read_text()), before)
                self.assertTrue((self.app / "keep.txt").exists())
                self.assertFalse(any(call[0] in ("bun", "cargo", "swift", "signal") for call in self.calls()))

    def test_non_launch_modes_preserve_other_checkout_and_stay_local_with_credentials(self):
        before = self.running_apps(target=False)
        for mode in ("build", "--build", "release", "smoke", "--smoke", "openui-smoke", "studio-smoke"):
            with self.subTest(mode=mode):
                self.log.unlink(missing_ok=True)
                args = [mode] if mode == "release" else ["--macos", mode]
                result = self.run_script(*args, script="build-and-run.sh")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(json.loads(self.state.read_text()), before)
                self.assertTrue((self.other / "keep.txt").exists())
                self.assertTrue((self.app / "Contents/MacOS/RushDino").exists())
                calls = self.calls()
                self.assertFalse(any(call[0] in ("xcrun", "ditto", "spctl", "signal", "open") for call in calls))
                signatures = [call for call in calls if call[0] == "codesign"]
                self.assertTrue(signatures)
                self.assertTrue(all(call[call.index("--sign") + 1] == "-" for call in signatures))
                if "smoke" in mode:
                    expected = ["RushDino", "--smoke"]
                    if mode == "openui-smoke":
                        expected.append("--openui-smoke")
                    self.assertIn(expected, calls)

    def test_launch_modes_stop_only_exact_bundle_and_its_known_child(self):
        for mode in (None, "run", "fast", "--fast", "debug", "--debug", "logs", "--logs", "verify", "--verify"):
            with self.subTest(mode=mode):
                before = self.running_apps()
                result = self.run_script("--macos", *([] if mode is None else [mode]), script="build-and-run.sh")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(json.loads(self.state.read_text()), [row for row in before if row[0] not in (91001, 91002)])
                self.assertTrue((self.other / "keep.txt").exists())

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


if __name__ == "__main__":
    unittest.main()
