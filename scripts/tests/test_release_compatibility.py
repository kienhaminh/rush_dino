"""Run the CI publication steps against stub binaries and a local gh stand-in."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[2]
ASSET = "rushdino-compatibility.json"


class ReleaseCompatibilityTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "scripts").symlink_to(ROOT / "scripts", target_is_directory=True)
        (self.root / "dist").mkdir()
        (self.root / "dist/binary").write_bytes(b"fixture")
        for path, content in [
            ("crates/common/src/constants.rs", "pub const API_VERSION: u32 = 4;\n"
             "pub const MIN_CLIENT_API_VERSION: u32 = 2;\npub const API_LEVEL: u32 = 31;\n"),
            ("crates/desktop/src/client/backend.rs", "pub const DESKTOP_API_VERSION: u32 = 3;\n"
             "pub const DESKTOP_API_LEVEL: u32 = 22;\n"),
        ]:
            target = self.root / path
            target.parent.mkdir(parents=True)
            target.write_text(content)
        gh = self.root / "gh"
        gh.write_text("""#!/bin/bash
echo "$@" >> commands
case "$2" in
  view) [[ $STATE != new ]] || exit 1
        if [[ $STATE != missing ]]; then echo rushdino-compatibility.json; fi ;;
  download) if [[ $STATE == conflict ]]; then echo different; else cat rushdino-compatibility.json; fi ;;
  create|upload) exit 0 ;;
  *) exit 2 ;;
esac
""")
        gh.chmod(0o755)

    def publish(self, kind, suffix="", state="new"):
        workflow = "cli" if kind == "server" else "desktop"
        tag = ("v" if kind == "server" else "desktop-v") + "0.2.0" + suffix
        yaml = (ROOT / f".github/workflows/release-{workflow}.yml").read_text()
        command = textwrap.dedent(yaml.split("- name: Publish GitHub Release\n")[1].split("run: |\n")[1])
        env = dict(PATH=str(self.root) + os.pathsep + os.environ["PATH"], TAG=tag,
                   DISPLAY_VERSION="v0.2.0" + suffix, STATE=state, PRERELEASE="true" if suffix else "false")
        log = self.root / "commands"
        log.write_text("")
        result = subprocess.run(["bash", "-c", command], cwd=self.root, env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, state != "conflict", result.stderr)
        return log.read_text()

    def test_publish_generates_compatibility_metadata_for_stable_and_prerelease_tags(self):
        for kind, fields in [
            ("server", {"apiVersion": 4, "apiLevel": 31, "minClientApiVersion": 2}),
            ("desktop", {"apiVersion": 3, "apiLevel": 22}),
        ]:
            for suffix in ("", "-beta.7"):
                with self.subTest(kind=kind, suffix=suffix):
                    log = self.publish(kind, suffix)
                    self.assertIn("release create", log)
                    self.assertIn("dist/binary " + ASSET, log)
                    self.assertEqual("--prerelease" in log, bool(suffix))
                    data = (self.root / ASSET).read_bytes()
                    self.assertLess(len(data), 4096)
                    self.assertEqual(json.loads(data.decode("utf-8")), {
                        "schema": 1, "kind": kind, "version": "0.2.0" + suffix, **fields,
                    })

    def test_publish_skips_matching_metadata_and_aborts_on_conflicting_existing_release(self):
        for kind in ("desktop", "server"):
            for state in ("missing", "same", "conflict"):
                with self.subTest(kind=kind, state=state):
                    log = self.publish(kind, state=state)
                    uploads = [line for line in log.splitlines() if line.startswith("release upload")]
                    metadata = [line for line in uploads if ASSET in line]
                    self.assertEqual(len(metadata), int(state == "missing"))
                    self.assertNotIn("--clobber", " ".join(metadata))
                    if state == "conflict":
                        self.assertFalse(uploads)
