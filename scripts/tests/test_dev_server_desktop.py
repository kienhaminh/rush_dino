import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time
import unittest


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts' / 'dev-server-desktop.sh'


class DevServerDesktopTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        (self.root / 'scripts').mkdir()
        (self.root / 'crates' / 'desktop').mkdir(parents=True)
        (self.root / 'target' / 'debug').mkdir(parents=True)
        (self.root / 'bin').mkdir()
        (self.root / 'home').mkdir()

        self.script = self.root / 'scripts' / 'dev-server-desktop.sh'
        shutil.copy(SCRIPT, self.script)
        self.script.chmod(self.script.stat().st_mode | stat.S_IXUSR)

        self.log = self.root / 'stub.log'
        self.env = os.environ.copy()
        self.env['PATH'] = f"{self.root / 'bin'}:{os.environ.get('PATH', '')}"
        self.env['HOME'] = str(self.root / 'home')
        self.env['TMPDIR'] = str(self.root / 'tmp')
        (self.root / 'tmp').mkdir()
        self.env['LOG'] = str(self.log)
        self.env.pop('RUSHDINO_URL', None)
        self.env.pop('RUSHDINO_SERVER_BIN', None)

        self._write_stub(
            'curl',
            'echo "curl:$*" >> "$LOG"\nexit 0\n',
        )

    def tearDown(self):
        self.tmp.cleanup()

    def _write_stub(self, name, body):
        path = self.root / 'bin' / name
        path.write_text(f"#!/usr/bin/env bash\nset -euo pipefail\n{body}")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return path

    def test_uses_rushdino_cli_package_and_cleans_up_server(self):
        server_pid_file = self.root / 'server.pid'
        self.env['SERVER_PID_FILE'] = str(server_pid_file)
        self._write_stub('curl', '[[ -s "$SERVER_PID_FILE" ]]\n')

        self._write_stub(
            'cargo',
            f'''echo "cargo:$PWD:$*" >> "$LOG"
if [[ "${{1:-}}" == "build" ]]; then
  if [[ "$*" != *"-p rushdino-cli --bin rushdino"* ]]; then
    echo "wrong package args: $*" >&2
    exit 101
  fi
  cat > "{self.root}/target/debug/rushdino" <<'SRV'
#!/usr/bin/env bash
echo $$ > "$SERVER_PID_FILE"
trap 'exit 0' TERM INT
while true; do sleep 0.2; done
SRV
  chmod +x "{self.root}/target/debug/rushdino"
  exit 0
fi
exit 0
''',
        )

        result = subprocess.run(
            ['bash', str(self.script), '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        events = self.log.read_text().splitlines()
        self.assertIn(f"cargo:{self.root}:build -p rushdino-cli --bin rushdino", events)
        self.assertIn(f"cargo:{self.root / 'crates' / 'desktop'}:run", events)

        server_pid = int(server_pid_file.read_text().strip())
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            try:
                os.kill(server_pid, 0)
                time.sleep(0.05)
            except ProcessLookupError:
                break
        with self.assertRaises(ProcessLookupError):
            os.kill(server_pid, 0)

    def test_fails_fast_when_initial_build_fails(self):
        self._write_stub(
            'cargo',
            'echo "error: mock compile failure" >&2\nexit 101\n',
        )
        self._write_stub('cargo-watch', 'exit 0\n')

        started = time.monotonic()
        result = subprocess.run(
            ['bash', str(self.script)],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        elapsed = time.monotonic() - started
        self.assertNotEqual(result.returncode, 0)
        self.assertLess(elapsed, 5.0)
        self.assertIn('mock compile failure', result.stderr)

    def test_aborts_immediately_when_cargo_watch_inner_command_fails(self):
        self._write_stub(
            'cargo',
            '''if [[ "${1:-}" == "watch" ]]; then
  echo "[Finished running. Exit status: 101]"
  while true; do sleep 0.2; done
fi
exit 0
''',
        )
        self._write_stub('curl', 'exit 1\n')
        self._write_stub('cargo-watch', 'exit 0\n')

        started = time.monotonic()
        result = subprocess.run(
            ['bash', str(self.script)],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        elapsed = time.monotonic() - started
        self.assertNotEqual(result.returncode, 0)
        self.assertLess(elapsed, 5.0)
        self.assertIn('Backend build/start failed', result.stderr)


if __name__ == '__main__':
    unittest.main()
