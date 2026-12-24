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
        names = [
            "bash", "uname", "dirname", "pwd", "grep", "head", "cut", "mkdir", "mktemp",
            "rm", "awk", "cp", "chmod", "mv", "sed", "seq", "env",
        ]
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

    def test_macos_binary_install_fetches_and_installs_cli(self):
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertEqual((self.install_dir / "rushdino").read_text(), "payload:rushdino-macos-aarch64")
        fetched = self.download_log.read_text().splitlines()
        self.assertIn("rushdino-macos-aarch64", fetched)
        self.assertIn("rushdino-macos-aarch64.sha256", fetched)
        self.assertFalse(list(self.install_dir.glob("*.tmp.*")))

    def test_server_options_only_advertise_and_accept_direct_https(self):
        env = {"PATH": str(self.tools), "HOME": str(self.root)}
        help_text = subprocess.check_output(
            ["/bin/bash", str(INSTALLER), "--help"], env=env, text=True
        )
        self.assertIn("--url https://host:28843", help_text)
        self.assertIn("install.sh --server", help_text)
        for args, error in [
            (["--server", "--unknown"], "Unknown option"),
            (["--url=https://example.org"], "only applies to --server"),
            (["--server", "--url", "http://example.org"], "must start with https://"),
        ]:
            with self.subTest(args=args):
                result = subprocess.run(
                    ["/bin/bash", str(INSTALLER), *args], env=env, text=True, capture_output=True
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(error, result.stderr)

    def test_linux_server_installs_https_and_prints_desktop_instructions(self):
        # Only the systemd socket check needs a fixture outside the isolated PATH.
        installer = self.root / "install.sh"
        installer.write_text(
            INSTALLER.read_text().replace(
                '[[ -S "/run/user/${service_uid}/bus" ]]', '[[ -f "$HOME/bus" ]]'
            )
        )
        fake_tool = """#!/bin/sh
name=${0##*/}
case "$name" in
  uname) case "$1" in -s) echo Linux ;; -m) echo x86_64 ;; esac; exit 0 ;;
  id) case "$1" in -un) echo operator ;; -u) echo 1001 ;; esac; exit 0 ;;
  sudo) exec "$@" ;;
  curl) if [ "$1" = --version ]; then echo 'curl 8.0'; exit 0; fi ;;
esac
echo "$name $*" >> "$HOME/calls"
case "$name $*" in
  "loginctl enable-linger operator") : > "$HOME/bus" ;;
  "ufw status") echo "Status: active" ;;
  "rushdino connect-code --json")
    [ "$FAIL_CODE" = 0 ] || exit 1
    printf '{"code":"sample-code","url":"%s","token":"private-token"}\\n' "$CODE_URL" ;;
esac
"""
        for name in (
            "uname", "id", "sudo", "systemctl", "loginctl", "ufw", "curl", "rushdino"
        ):
            tool = self.tools / name
            tool.unlink(missing_ok=True)
            tool.write_text(fake_tool)
            tool.chmod(0o755)

        custom = "https://custom.test:28843"
        calls = self.root / "calls"
        for args, public_url, fail_code in [
            ([], "", False),
            (["--url", custom + "/"], "", False),
            (["--url=" + custom], "https://ignored.test", True),
            ([], custom, True),
        ]:
            with self.subTest(args=args, public_url=public_url, fail_code=fail_code):
                specified = bool(args or public_url)
                address = custom if specified else "https://host.test:28843"
                calls.write_text("")
                result = subprocess.run(
                    ["/bin/bash", str(installer), "--server", *args],
                    env={
                        "PATH": f"{self.tools}:{self.install_dir}",
                        "HOME": str(self.root),
                        "RUSHDINO_BINARY": str(self.tools / "rushdino"),
                        "RUSHDINO_INSTALL_DIR": str(self.install_dir),
                        "RUSHDINO_PUBLIC_URL": public_url,
                        "CODE_URL": address,
                        "FAIL_CODE": "1" if fail_code else "0",
                    },
                    text=True,
                    capture_output=True,
                    timeout=10,
                )
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual(
                    calls.read_text().splitlines(),
                    [
                        "loginctl enable-linger operator",
                        "ufw status",
                        "ufw allow 28843/tcp",
                        "rushdino init --remote" + (f" --url {custom}" if specified else ""),
                        "rushdino start",
                        "curl -fsS http://127.0.0.1:28847/healthz",
                        "curl -fsSk --max-time 3 https://127.0.0.1:28843/healthz",
                        "rushdino connect-code --json",
                    ],
                )
                self.assertIn(f"Address: {address}", result.stdout)
                self.assertIn("Remote server", result.stdout)
                self.assertIn("cloud firewall", result.stdout)
                self.assertNotIn("private-token", result.stdout)
                if fail_code:
                    self.assertIn("Run rushdino connect-code", result.stdout)
                else:
                    self.assertIn("sample-code", result.stdout)
                if not specified:
                    self.assertIn("rerun with --url", result.stdout)

    def test_source_install_needs_no_openssl_and_preserves_build_environment(self):
        fake_tool = """#!/usr/bin/python3
import json, os, sys
from pathlib import Path
name, args = Path(sys.argv[0]).name, sys.argv[1:]
with open(os.environ["FAKE_SOURCE_LOG"], "a") as log:
    log.write(json.dumps({
        "tool": name, "args": args,
        "environment": {key: os.environ.get(key) for key in ("OPENSSL_DIR", "PKG_CONFIG_PATH")},
    }) + "\\n")
if name == "brew" and args == ["--prefix", "openssl"]:
    print("/unneeded/openssl")
elif name == "brew" and args[:1] == ["install"] and all(p in ("gcc", "pkgconf") for p in args[1:]):
    pass
elif name == "cargo" and args == ["--version"]:
    print("cargo 1.0.0 fixture")
elif name == "cargo" and args[:2] == ["build", "--release"]:
    binary = Path("target/release/rushdino")
    binary.parent.mkdir(parents=True, exist_ok=True)
    binary.write_text("source-build")
elif name == "pagesize":
    print("4096")
elif name == "vm_stat":
    print("Pages free: 2097152.")
else:
    raise SystemExit("Unexpected source-install tool call: " + name + " " + " ".join(args))
"""
        cases = [
            (None, {}, []),
            (
                "cc",
                {
                    "OPENSSL_DIR": "/caller/openssl",
                    "PKG_CONFIG_PATH": "/caller/pkgconfig",
                },
                ["gcc"],
            ),
            (
                "pkg-config",
                {
                    "OPENSSL_DIR": "/caller/openssl",
                    "PKG_CONFIG_PATH": "/caller/pkgconfig",
                },
                ["pkgconf"],
            ),
        ]
        for missing, build_environment, packages in cases:
            with (
                self.subTest(missing=missing),
                tempfile.TemporaryDirectory(dir=self.root) as temporary,
            ):
                checkout = Path(temporary) / "source checkout"
                installer = checkout / "scripts/install.sh"
                installer.parent.mkdir(parents=True)
                installer.write_text(INSTALLER.read_text())
                (checkout / "Cargo.toml").write_text("[workspace]\n")
                tools = Path(temporary) / "tools"
                tools.mkdir()
                for name in (
                    "cc",
                    "pkg-config",
                    "brew",
                    "cargo",
                    "pagesize",
                    "vm_stat",
                ):
                    if name != missing:
                        tool = tools / name
                        tool.write_text(fake_tool)
                        tool.chmod(0o755)
                log = Path(temporary) / "tools.jsonl"
                install_dir = Path(temporary) / "bin"
                install_dir.mkdir()
                env = {
                    "PATH": f"{tools}:{self.tools}:{install_dir}",
                    "HOME": temporary,
                    "NO_COLOR": "1",
                    "RUSHDINO_BUILD_FROM_SOURCE": "1",
                    "RUSHDINO_INSTALL_DIR": str(install_dir),
                    "FAKE_DOWNLOAD_LOG": str(self.download_log),
                    "FAKE_SOURCE_LOG": str(log),
                    **build_environment,
                }
                result = subprocess.run(
                    ["/bin/bash", str(installer)],
                    cwd=checkout,
                    env=env,
                    text=True,
                    capture_output=True,
                    timeout=15,
                )
                calls = [json.loads(line) for line in log.read_text().splitlines()]
                self.assertEqual(
                    [
                        call
                        for call in calls
                        if any("openssl" in arg.lower() for arg in call["args"])
                    ],
                    [],
                    "OpenSSL must not be probed or installed: "
                    + result.stdout
                    + result.stderr,
                )
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                builds = [
                    call
                    for call in calls
                    if call["tool"] == "cargo" and call["args"][:1] == ["build"]
                ]
                self.assertEqual(len(builds), 1)
                self.assertEqual(
                    builds[0]["environment"],
                    {
                        key: build_environment.get(key)
                        for key in ("OPENSSL_DIR", "PKG_CONFIG_PATH")
                    },
                )
                self.assertEqual(
                    [call["args"] for call in calls if call["tool"] == "brew"],
                    [["install", *packages]] if packages else [],
                )
                self.assertEqual((install_dir / "rushdino").read_text(), "source-build")
                self.assertTrue(os.access(install_dir / "rushdino", os.X_OK))
                self.assertFalse(list(install_dir.glob("*.tmp.*")))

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
