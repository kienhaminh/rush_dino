"""Isolated integration checks for stable release installation."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
INSTALLER = ROOT / "scripts" / "install.sh"


class ReleaseInstallTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.tools = self.root / "tools"
        self.tools.mkdir()
        self.install_dir = self.root / "bin"
        self.install_dir.mkdir()
        self.download_log = self.root / "downloads.txt"
        self._install_fake_curl()
        self._link_tools()

    def tearDown(self):
        self.temp.cleanup()

    def _install_fake_curl(self):
        script = self.tools / "curl"
        script.write_text(
            "#!/usr/bin/python3\n"
            "import hashlib, os, sys, urllib.parse\n"
            "args=sys.argv[1:]\n"
            "if '--version' in args:\n print('curl 8.0.0'); raise SystemExit(0)\n"
            "url=next((x for x in args if x.startswith('http')), '')\n"
            "if '/releases/latest' in url:\n print('{\\\"tag_name\\\":\\\"v9.8.7\\\"}'); raise SystemExit(0)\n"
            "name=urllib.parse.urlparse(url).path.rsplit('/',1)[-1]\n"
            "open(os.environ['FAKE_DOWNLOAD_LOG'],'a').write(name+'\\n')\n"
            "if name.endswith('.sha256'):\n"
            " asset=name[:-7]; data=('payload:'+asset).encode(); digest=hashlib.sha256(data).hexdigest()\n"
            " if os.environ.get('FAKE_CHECKSUM_MODE')=='wrong-hash': digest='0'*64\n"
            " if os.environ.get('FAKE_CHECKSUM_MODE')=='wrong-name': asset='other-binary'\n"
            " body=digest+'  '+asset+'\\n'\n"
            "else: body='payload:'+name\n"
            "if '-o' in args: open(args[args.index('-o')+1],'w' if isinstance(body,str) else 'wb').write(body)\n"
            "else: sys.stdout.write(body)\n"
        )
        script.chmod(0o755)

    def _link_tools(self):
        names = ["bash", "uname", "dirname", "pwd", "grep", "head", "cut", "mkdir", "mktemp", "rm", "awk", "cp", "chmod", "mv"]
        for name in names:
            source = Path("/bin") / name
            if not source.exists():
                source = Path("/usr/bin") / name
            (self.tools / name).symlink_to(source)
        uname = self.tools / "uname"
        uname.unlink()
        uname.write_text("#!/bin/sh\ncase \"$1\" in -s) echo Darwin ;; -m) echo arm64 ;; *) /usr/bin/uname \"$@\" ;; esac\n")
        uname.chmod(0o755)

    def run_installer(self, *, without_hash_tools=False, checksum_mode=None):
        env = os.environ.copy()
        env.update(
            PATH=str(self.tools) if without_hash_tools else f"{self.tools}:{env['PATH']}",
            HOME=str(self.root),
            NO_COLOR="1",
            RUSHDINO_BINARY_INSTALL="1",
            RUSHDINO_INSTALL_DIR=str(self.install_dir),
            FAKE_DOWNLOAD_LOG=str(self.download_log),
        )
        if checksum_mode:
            env["FAKE_CHECKSUM_MODE"] = checksum_mode
        return subprocess.run(["/bin/bash", str(INSTALLER)], env=env, text=True, capture_output=True)

    def test_macos_binary_install_fetches_and_installs_cli_and_supervisor(self):
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertEqual((self.install_dir / "rushdino").read_text(), "payload:rushdino-macos-aarch64")
        self.assertEqual((self.install_dir / "rushdino-supervisor").read_text(), "payload:rushdino-supervisor-macos-aarch64")
        fetched = self.download_log.read_text().splitlines()
        self.assertIn("rushdino-macos-aarch64", fetched)
        self.assertIn("rushdino-macos-aarch64.sha256", fetched)
        self.assertIn("rushdino-supervisor-macos-aarch64", fetched)
        self.assertIn("rushdino-supervisor-macos-aarch64.sha256", fetched)
        self.assertFalse(list(self.install_dir.glob("*.tmp.*")))

    def test_refuses_to_install_without_sha256_tool(self):
        result = self.run_installer(without_hash_tools=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing to install an unverified binary", result.stderr + result.stdout)
        self.assertFalse((self.install_dir / "rushdino").exists())

    def test_refuses_checksum_with_wrong_filename_or_digest(self):
        for mode in ("wrong-name", "wrong-hash"):
            with self.subTest(mode=mode):
                self.install_dir.joinpath("rushdino").unlink(missing_ok=True)
                result = self.run_installer(checksum_mode=mode)
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse((self.install_dir / "rushdino").exists())


if __name__ == "__main__":
    unittest.main()
