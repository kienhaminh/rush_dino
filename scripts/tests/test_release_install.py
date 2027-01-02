"""Isolated integration checks for stable release installation."""

import os
from pathlib import Path
import shutil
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
        shasum_bin = shutil.which("shasum")
        sha256sum_bin = shutil.which("sha256sum")
        if shasum_bin:
            sha_cmd = f'"{shasum_bin}" -a 256'
        else:
            sha_cmd = f'"{sha256sum_bin or "/usr/bin/sha256sum"}"'
        script = self.tools / "curl"
        script.write_text(
            "#!/bin/sh\n"
            'url=""\n'
            'out=""\n'
            'prev=""\n'
            'for a in "$@"; do\n'
            '  if [ "$a" = "--version" ]; then echo "curl 8.0.0"; exit 0; fi\n'
            '  if [ "$prev" = "-o" ]; then out="$a"; fi\n'
            '  case "$a" in http*) url="$a" ;; esac\n'
            '  prev="$a"\n'
            'done\n'
            'case "$url" in\n'
            '  */releases/latest*) printf \'{"tag_name":"v9.8.7"}\\n\'; exit 0 ;;\n'
            'esac\n'
            'name="${url##*/}"\n'
            'name="${name%%\\?*}"\n'
            'printf \'%s\\n\' "$name" >> "$FAKE_DOWNLOAD_LOG"\n'
            'case "$name" in\n'
            '  *.sha256)\n'
            '    asset="${name%.sha256}"\n'
            f'    digest=$(printf \'%s\' "payload:$asset" | {sha_cmd} | awk \'{{print $1}}\')\n'
            '    if [ "${FAKE_CHECKSUM_MODE:-}" = "wrong-hash" ]; then\n'
            '      digest="0000000000000000000000000000000000000000000000000000000000000000"\n'
            '    fi\n'
            '    if [ "${FAKE_CHECKSUM_MODE:-}" = "wrong-name" ]; then asset="other-binary"; fi\n'
            '    if [ -n "$out" ]; then\n'
            '      printf \'%s  %s\\n\' "$digest" "$asset" > "$out"\n'
            '    else\n'
            '      printf \'%s  %s\\n\' "$digest" "$asset"\n'
            '    fi\n'
            '    ;;\n'
            '  *)\n'
            '    if [ -n "$out" ]; then\n'
            '      printf \'%s\' "payload:$name" > "$out"\n'
            '    else\n'
            '      printf \'%s\' "payload:$name"\n'
            '    fi\n'
            '    ;;\n'
            'esac\n'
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
        fake_tool = r'''#!/bin/sh
name="${0##*/}"
ossl="${OPENSSL_DIR+1:${OPENSSL_DIR}}"
pkgc="${PKG_CONFIG_PATH+1:${PKG_CONFIG_PATH}}"
printf '%s\037%s\037%s' "$name" "$ossl" "$pkgc" >> "$FAKE_SOURCE_LOG"
for a in "$@"; do printf '\037%s' "$a" >> "$FAKE_SOURCE_LOG"; done
printf '\036' >> "$FAKE_SOURCE_LOG"
case "$name" in
  brew)
    if [ "$1" = "--prefix" ] && [ "$2" = "openssl" ] && [ $# -eq 2 ]; then
      echo "/unneeded/openssl"
      exit 0
    elif [ "$1" = "install" ]; then
      shift
      for p in "$@"; do
        case "$p" in gcc|pkgconf) ;; *) echo "Unexpected brew package: $p" >&2; exit 1 ;; esac
      done
      exit 0
    fi
    ;;
  cargo)
    if [ "$1" = "--version" ] && [ $# -eq 1 ]; then
      echo "cargo 1.0.0 fixture"
      exit 0
    elif [ "$1" = "build" ] && [ "$2" = "--release" ]; then
      mkdir -p target/release
      printf 'source-build' > target/release/rushdino
      exit 0
    fi
    ;;
  pagesize) echo "4096"; exit 0 ;;
  vm_stat) echo "Pages free: 2097152."; exit 0 ;;
esac
echo "Unexpected source-install tool call: $name $*" >&2
exit 1
'''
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
                log = Path(temporary) / "tools.log"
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
                calls = []
                for rec in log.read_text().split("\x1e"):
                    if not rec:
                        continue
                    tool_name, ossl_raw, pkgc_raw, *tool_args = rec.split("\x1f")
                    calls.append(
                        {
                            "tool": tool_name,
                            "args": tool_args,
                            "environment": {
                                "OPENSSL_DIR": ossl_raw[2:] if ossl_raw.startswith("1:") else None,
                                "PKG_CONFIG_PATH": pkgc_raw[2:] if pkgc_raw.startswith("1:") else None,
                            },
                        }
                    )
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
