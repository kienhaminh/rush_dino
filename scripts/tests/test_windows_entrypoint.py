"""PowerShell-to-Bash contract tests; WSL and external installers are fixtures."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
PWSH = os.environ.get("RUSHDINO_TEST_PWSH") or shutil.which("pwsh")


@unittest.skipUnless(PWSH and os.name == "posix", "requires PowerShell and Unix fixture executables")
class WindowsEntrypointTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.tools = self.root / "tools"
        self.tools.mkdir()
        self.home = self.root / "home"
        self.home.mkdir()
        self.source = self.root / "checkout spaces ' ; $(touch INJECTED)"
        (self.source / "scripts").mkdir(parents=True)
        (self.source / "web").mkdir()
        (self.source / "Cargo.toml").write_text("[workspace]\n")
        (self.source / "scripts/build-and-run.sh").write_text(
            'printf "%s" "$1" > "$TEST_RESULT"\nexit "${TEST_CHILD_EXIT:-0}"\n'
        )
        self.env = dict(os.environ, OS="Windows_NT", HOME=str(self.home),
                        LOCALAPPDATA=str(self.root / "local"), PROCESSOR_ARCHITECTURE="AMD64", PROCESSOR_ARCHITEW6432="",
                        PATH=f"{self.tools}:{os.environ['PATH']}",
                        GH_TOKEN="", GITHUB_TOKEN="", TEST_GH_TOKEN="", TEST_RESULT=str(self.root / "result"),
                        TEST_WSL_LOG=str(self.root / "wsl.json"))
        self.tool("gh", '#!/bin/sh\n[ "$1 $2" = "auth token" ] || exit 1\n[ -n "$TEST_GH_TOKEN" ] || exit 1\nprintf "%s\n" "$TEST_GH_TOKEN"\n')
        self.tool("id", '#!/bin/sh\necho "${TEST_UID:-1000}"\n')
        self.tool("cargo", "#!/bin/sh\nexit 0\n")
        self.tool("bun", '#!/bin/sh\nexit "${TEST_BUN_EXIT:-0}"\n')
        self.tool("wsl.exe", f"#!{sys.executable}\n" + r'''
import json, os, subprocess, sys
args = sys.argv[1:]
if args == ['--list', '--verbose']:
    print('  NAME                   STATE           VERSION')
    print('* ' + os.environ.get('TEST_DISTRO', 'Ubuntu-24.04') + '  Stopped  ' + os.environ.get('TEST_WSL_VERSION', '2'))
    raise SystemExit(int(os.environ.get('TEST_LIST_EXIT', '0')))
payload = sys.stdin.buffer.read()
if os.environ.get('TEST_CRLF'):
    payload = payload.replace(b'\n', b'\r\n')
with open(os.environ['TEST_WSL_LOG'], 'w') as f:
    json.dump(args, f)
result = subprocess.run(args[args.index('--exec') + 1:], input=payload)
raise SystemExit(result.returncode)
''')
        self.tool("curl", f"#!{sys.executable}\n" + r'''
import pathlib, sys
path = pathlib.Path(sys.argv[sys.argv.index('-o') + 1])
path.write_text('printf "%s\\n%s" "$RUSHDINO_BINARY_INSTALL" "$RUSHDINO_INSTALL_DIR" > "$TEST_RESULT"\nprintf "#!/bin/sh\\nexit 0\\n" > "$RUSHDINO_INSTALL_DIR/rushdino"\nchmod +x "$RUSHDINO_INSTALL_DIR/rushdino"\nexit "${TEST_CHILD_EXIT:-0}"\n')
''')

    def test_native_build_and_run_propagates_failures_without_wsl(self):
        script = self.source / "scripts/windows.ps1"
        shutil.copyfile(ROOT / "scripts/windows.ps1", script)
        binary = self.source / "target/debug/rushdino.exe"
        binary.parent.mkdir(parents=True)
        binary.write_text('#!/bin/sh\n[ "$1" = "--help" ] && exit 0\nprintf "%s" "$*" > "$TEST_RESULT"\nexit 0\n')
        binary.chmod(0o755)
        command = [PWSH, "-NoProfile", "-File", str(script), "-Action", "run"]
        result = subprocess.run(command, env=self.env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "result").read_text(), "start --foreground")
        self.assertFalse((self.root / "wsl.json").exists())
        (self.root / "result").unlink()
        self.env["TEST_BUN_EXIT"] = "7"
        result = subprocess.run(command, env=self.env, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / "result").exists())

    def tearDown(self):
        self.temp.cleanup()

    def tool(self, name, contents):
        path = self.tools / name
        path.write_text(contents)
        path.chmod(0o755)

    def run_action(self, action="install", script=None, **env):
        args = [PWSH, "-NoProfile", "-File", str(script or ROOT / "scripts/windows-wsl.ps1"), "-Action", action]
        if action != "install":
            args += ["-LinuxSourcePath", str(self.source)]
        return subprocess.run(args, env=dict(self.env, **env), capture_output=True, text=True, timeout=30)

    def test_install_targets_linux_user_directory_and_preserves_failure(self):
        result = self.run_action(TEST_CHILD_EXIT="37")
        self.assertEqual(result.returncode, 37, result.stdout + result.stderr)
        self.assertEqual((self.root / "result").read_text(), f"1\n{self.home}/.local/bin")

    def test_build_and_dev_preserve_literal_source_path(self):
        for action, expected in [("build", "build"), ("dev", "run")]:
            with self.subTest(action=action):
                result = self.run_action(action)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual((self.root / "result").read_text(), expected)
        self.assertFalse((ROOT / "INJECTED").exists())
        self.assertFalse((self.source / "INJECTED").exists())
        self.assertEqual(json.loads((self.root / "wsl.json").read_text())[:2],
                         ["--distribution", "Ubuntu-24.04"])

    def test_build_propagates_dependency_and_build_failure(self):
        result = self.run_action("build", TEST_BUN_EXIT="23")
        self.assertEqual(result.returncode, 23, result.stdout + result.stderr)
        self.assertFalse((self.root / "result").exists())
        result = self.run_action("build", TEST_CHILD_EXIT="29")
        self.assertEqual(result.returncode, 29, result.stdout + result.stderr)

    def test_windows_checkout_and_pipeline_line_endings(self):
        script = self.root / "windows-crlf.ps1"
        script.write_bytes((ROOT / "scripts/windows-wsl.ps1").read_text().replace("\n", "\r\n").encode())
        result = self.run_action("build", script=script, TEST_CRLF="1")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((self.root / "result").read_text(), "build")

    def test_refuses_wrong_distribution_wsl1_and_root(self):
        for env, message in [({"TEST_DISTRO": "Other"}, "was not found"),
                             ({"TEST_WSL_VERSION": "1"}, "must use WSL2"),
                             ({"TEST_UID": "0"}, "non-root")]:
            with self.subTest(env=env):
                result = self.run_action(**env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stdout + result.stderr)
                self.assertFalse((self.root / "result").exists())

    def run_bootstrap(self, **env):
        harness = self.root / "bootstrap-test.ps1"
        candidate = self.root / "release.exe"
        candidate.write_text('#!/bin/sh\nexit "${TEST_NATIVE_EXIT:-0}"\n')
        candidate.chmod(0o755)
        harness.write_text('''
class MockAwaiter {
    [object]$Value
    MockAwaiter([object]$value) { $this.Value = $value }
    [MockAwaiter]GetAwaiter() { return $this }
    [object]GetResult() { return $this.Value }
}
class MockHandler {
    [bool]$AllowAutoRedirect = $true
    [void]Dispose() {}
}
class MockHeaders {
    [string]$Authorization
    [string]$Accept
    [string]$UserAgent
    [bool]TryAddWithoutValidation([string]$name, [string]$value) {
        if ($name -eq 'Authorization') { $this.Authorization = $value }
        if ($name -eq 'Accept') { $this.Accept = $value }
        if ($name -eq 'User-Agent') { $this.UserAgent = $value }
        return $true
    }
}
class MockContent {
    [bool]$Checksum
    MockContent([bool]$checksum) { $this.Checksum = $checksum }
    [MockAwaiter]ReadAsStreamAsync() {
        if ($this.Checksum) {
            $hash = (Get-FileHash $env:TEST_CANDIDATE -Algorithm SHA256).Hash
            $name = 'rushdino-windows-x86_64.exe'
            if ($env:TEST_BAD_CHECKSUM -eq 'hash') { $hash = '0' * 64 }
            if ($env:TEST_BAD_CHECKSUM -eq 'name') { $name = 'other.exe' }
            $bytes = [System.Text.Encoding]::UTF8.GetBytes("$hash  $name")
        } else { $bytes = [IO.File]::ReadAllBytes($env:TEST_CANDIDATE) }
        return [MockAwaiter]::new([IO.MemoryStream]::new($bytes))
    }
}
class MockResponse {
    [int]$StatusCode
    [object]$Headers
    [object]$Content
    MockResponse([bool]$checksum) {
        if ($env:TEST_REDIRECT) {
            $hostName = if ($env:TEST_REDIRECT -eq 'untrusted') { 'evil.invalid' } else { 'release-assets.githubusercontent.com' }
            $this.StatusCode = 302
            $this.Headers = @{ Location = "https://$hostName/asset/$(if ($checksum) { '456' } else { '123' })?signed=temporary" }
        } else {
            $this.StatusCode = 200
            $this.Content = [MockContent]::new($checksum)
        }
    }
    [void]Dispose() {}
}
class MockHttpClient {
    [MockHandler]$Handler
    [MockHeaders]$DefaultRequestHeaders
    [TimeSpan]$Timeout
    MockHttpClient([MockHandler]$handler) {
        $this.Handler = $handler
        $this.DefaultRequestHeaders = [MockHeaders]::new()
    }
    [MockAwaiter]GetAsync([string]$url) {
        if ($this.Handler.AllowAutoRedirect) { throw 'authenticated request must not follow redirects' }
        if ($this.Timeout.TotalSeconds -ne 180) { throw 'asset request must retain its timeout' }
        if ($env:TEST_ASSET_FAIL) { throw "fake asset failure containing $env:TEST_EXPECT_TOKEN" }
        if ($this.DefaultRequestHeaders.Authorization -cne "Bearer $env:TEST_EXPECT_TOKEN" -or $this.DefaultRequestHeaders.Accept -ne 'application/octet-stream' -or $this.DefaultRequestHeaders.UserAgent -ne 'RushDino-Installer') { throw 'wrong asset authentication' }
        if ($url -notin @('https://api.github.com/repos/kienhaminh/rush_dino/releases/assets/123', 'https://api.github.com/repos/kienhaminh/rush_dino/releases/assets/456')) { throw 'unexpected private asset URL' }
        return [MockAwaiter]::new([MockResponse]::new($url.EndsWith('/456')))
    }
    [void]Dispose() {}
}
function New-Object {
    param([Parameter(Position=0)][string]$TypeName, [object[]]$ArgumentList)
    if ($TypeName -eq 'System.Net.Http.HttpClientHandler') { return [MockHandler]::new() }
    if ($TypeName -eq 'System.Net.Http.HttpClient') { return [MockHttpClient]::new($ArgumentList[0]) }
    throw 'unexpected New-Object call'
}
function Get-FileHash {
    param([Parameter(Position=0)][string]$LiteralPath, [string]$Algorithm)
    # The fixture executable is a shell script; Windows does not require this mode bit.
    if ($LiteralPath -ne $env:TEST_CANDIDATE -and $LiteralPath.EndsWith('.exe')) { & chmod +x $LiteralPath }
    Microsoft.PowerShell.Utility\\Get-FileHash -LiteralPath $LiteralPath -Algorithm $Algorithm
}
function Invoke-RestMethod {
    param([string]$Uri, [int]$TimeoutSec, [hashtable]$Headers, [int]$MaximumRedirection)
    if ($env:TEST_REST_FAIL) { throw "fake failure containing $env:TEST_EXPECT_TOKEN" }
    if ($env:TEST_EXPECT_TOKEN -and $MaximumRedirection -ne 0) { throw 'metadata must not follow redirects' }
    if ($Uri -ne 'https://api.github.com/repos/kienhaminh/rush_dino/releases/latest') { throw 'unexpected metadata' }
    if ($env:TEST_EXPECT_TOKEN) {
        if ($Headers.Authorization -cne "Bearer $env:TEST_EXPECT_TOKEN") { throw 'wrong metadata authentication' }
    } elseif ($Headers.Authorization) { throw 'unexpected metadata authentication' }
    $assets = @(@{name='rushdino-windows-x86_64.exe'; id=123; browser_download_url='https://untrusted.invalid/asset'}, @{name='rushdino-windows-x86_64.exe.sha256'; id=456; browser_download_url='https://untrusted.invalid/checksum'})
    if ($env:TEST_BAD_ASSET_ID) { $assets[0].id = '123/unsafe' }
    if ($env:TEST_MISSING_ASSET) { $assets = @() }
    return @{tag_name='v9.8.7'; assets=$assets; draft=$false; prerelease=$false}
}
function Invoke-WebRequest {
    param([switch]$UseBasicParsing, [string]$Uri, [string]$OutFile, [int]$TimeoutSec, [hashtable]$Headers, [int]$MaximumRedirection)
    if ($env:TEST_EXPECT_TOKEN) {
        if ($Headers.Authorization) { throw 'token leaked to redirect' }
        if (-not $Uri.StartsWith('https://release-assets.githubusercontent.com/asset/')) { throw 'unexpected asset redirect' }
        $isChecksum = $Uri.Contains('/456?')
    } else {
        if ($Headers.Authorization) { throw 'unexpected download authentication' }
        if (-not $Uri.StartsWith('https://github.com/kienhaminh/rush_dino/releases/download/v9.8.7/')) { throw 'unexpected public download' }
        $isChecksum = $Uri.EndsWith('.sha256')
    }
    if ($isChecksum) {
        $hash = (Get-FileHash $env:TEST_CANDIDATE -Algorithm SHA256).Hash
        $name = 'rushdino-windows-x86_64.exe'
        if ($env:TEST_BAD_CHECKSUM -eq 'hash') { $hash = '0' * 64 }
        if ($env:TEST_BAD_CHECKSUM -eq 'name') { $name = 'other.exe' }
        [IO.File]::WriteAllText($OutFile, "$hash  $name")
    } else { Copy-Item -LiteralPath $env:TEST_CANDIDATE -Destination $OutFile }
}
try {
    & ([scriptblock]::Create([IO.File]::ReadAllText($env:TEST_INSTALLER))) -NoPath -InstallDirectory $env:TEST_WINDOWS_BIN
    Write-Output 'HOST_SURVIVED_SUCCESS'
} catch {
    Write-Output "HOST_SURVIVED_FAILURE: $_"
    exit 17
}
''')
        return subprocess.run([PWSH, "-NoProfile", "-File", str(harness)],
                              env=dict(self.env, TEST_CANDIDATE=str(candidate),
                                       TEST_INSTALLER=str(ROOT / "scripts/install.ps1"),
                                       TEST_WINDOWS_BIN=str(self.root / "windows-bin"), **env),
                              capture_output=True, text=True, timeout=30)

    def test_downloaded_install_creates_verified_native_executable_without_wsl(self):
        result = self.run_bootstrap()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("HOST_SURVIVED_SUCCESS", result.stdout)
        self.assertEqual((self.root / "windows-bin/rushdino.exe").read_bytes(), (self.root / "release.exe").read_bytes())
        self.assertFalse((self.root / "wsl.json").exists())

    def test_private_release_uses_fixed_authenticated_asset_api_without_leaking_token(self):
        for variables, expected in [
            ({"GH_TOKEN": "first-secret", "GITHUB_TOKEN": "second-secret", "TEST_GH_TOKEN": "cli-secret"}, "first-secret"),
            ({"GITHUB_TOKEN": "second-secret", "TEST_GH_TOKEN": "cli-secret"}, "second-secret"),
            ({"TEST_GH_TOKEN": "cli-secret"}, "cli-secret"),
        ]:
            with self.subTest(source=expected):
                (self.root / "windows-bin/rushdino.exe").unlink(missing_ok=True)
                result = self.run_bootstrap(TEST_EXPECT_TOKEN=expected, **variables)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                for secret in ["first-secret", "second-secret", "cli-secret"]:
                    self.assertNotIn(secret, result.stdout + result.stderr)
                self.assertEqual((self.root / "windows-bin/rushdino.exe").read_bytes(), (self.root / "release.exe").read_bytes())

    def test_private_redirect_never_receives_auth_and_rejects_untrusted_host(self):
        result = self.run_bootstrap(GH_TOKEN="redirect-secret", TEST_EXPECT_TOKEN="redirect-secret", TEST_REDIRECT="trusted")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("redirect-secret", result.stdout + result.stderr)
        target = self.root / "windows-bin/rushdino.exe"
        self.assertTrue(target.exists())
        result = self.run_bootstrap(GH_TOKEN="redirect-secret", TEST_EXPECT_TOKEN="redirect-secret", TEST_REDIRECT="untrusted")
        self.assertEqual(result.returncode, 17, result.stdout + result.stderr)
        self.assertIn("untrusted release asset redirect", result.stdout + result.stderr)
        self.assertNotIn("redirect-secret", result.stdout + result.stderr)
        self.assertEqual(target.read_bytes(), (self.root / "release.exe").read_bytes())

    def test_verified_reinstall_replaces_existing_executable(self):
        target = self.root / "windows-bin/rushdino.exe"
        target.parent.mkdir()
        target.write_bytes(b"previous executable")
        result = self.run_bootstrap()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(target.read_bytes(), (self.root / "release.exe").read_bytes())

    def test_authentication_failures_do_not_disclose_token(self):
        result = self.run_bootstrap(GH_TOKEN="sensitive-secret", TEST_EXPECT_TOKEN="sensitive-secret", TEST_REST_FAIL="1")
        self.assertEqual(result.returncode, 17, result.stdout + result.stderr)
        self.assertIn("Could not fetch the latest GitHub release", result.stdout + result.stderr)
        self.assertNotIn("sensitive-secret", result.stdout + result.stderr)

    def test_asset_request_failure_is_redacted_and_preserves_binary(self):
        target = self.root / "windows-bin/rushdino.exe"
        target.parent.mkdir()
        target.write_bytes(b"previous executable")
        result = self.run_bootstrap(GH_TOKEN="asset-secret", TEST_EXPECT_TOKEN="asset-secret", TEST_ASSET_FAIL="1")
        self.assertEqual(result.returncode, 17, result.stdout + result.stderr)
        self.assertIn("Could not download release asset", result.stdout + result.stderr)
        self.assertNotIn("asset-secret", result.stdout + result.stderr)
        self.assertEqual(target.read_bytes(), b"previous executable")

    def test_private_release_rejects_invalid_asset_id_before_download(self):
        result = self.run_bootstrap(GH_TOKEN="do-not-leak", TEST_EXPECT_TOKEN="do-not-leak", TEST_BAD_ASSET_ID="1")
        self.assertEqual(result.returncode, 17, result.stdout + result.stderr)
        self.assertNotIn("do-not-leak", result.stdout + result.stderr)
        self.assertFalse((self.root / "windows-bin/rushdino.exe").exists())

    def test_downloaded_install_rejects_tampering_and_preserves_existing_binary(self):
        target = self.root / "windows-bin/rushdino.exe"
        target.parent.mkdir()
        target.write_bytes(b"previous executable")
        for mode in ["hash", "name"]:
            with self.subTest(mode=mode):
                result = self.run_bootstrap(TEST_BAD_CHECKSUM=mode)
                self.assertEqual(result.returncode, 17, result.stdout + result.stderr)
                self.assertEqual(target.read_bytes(), b"previous executable")
                self.assertIn("HOST_SURVIVED_FAILURE", result.stdout)

    def test_downloaded_install_failure_keeps_host_open(self):
        for env in [{"TEST_NATIVE_EXIT": "37"}, {"TEST_MISSING_ASSET": "1"}]:
            with self.subTest(env=env):
                result = self.run_bootstrap(**env)
                self.assertEqual(result.returncode, 17, result.stdout + result.stderr)
                self.assertIn("HOST_SURVIVED_FAILURE", result.stdout)
                self.assertFalse((self.root / "windows-bin/rushdino.exe").exists())


if __name__ == "__main__":
    unittest.main()
