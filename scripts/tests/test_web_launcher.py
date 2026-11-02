"""Exercise development process ownership and the explicit production build."""
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]


class WebLauncher(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name in ('scripts', 'web/src', 'crates/example/src', 'bin', 'target/debug'):
            (self.root / name).mkdir(parents=True)
        for name in ('build-and-run.sh', 'dev-watch.sh', 'dev-run.py'):
            if (ROOT / 'scripts' / name).exists():
                shutil.copy(ROOT / 'scripts' / name, self.root / 'scripts' / name)
        self.log = self.root / 'events'
        self.source = self.root / 'crates/example/src/lib.rs'
        self.source.write_text('// initial\n')
        with socket.socket() as listener:
            listener.bind(('127.0.0.1', 0))
            port = listener.getsockname()[1]
        self.env = {key: value for key, value in os.environ.items() if not key.startswith('RUSHDINO_')}
        self.env.update(PATH=f"{self.root / 'bin'}:{os.environ['PATH']}",
                        LOG=str(self.log), RUSHDINO_HOME=str(self.root / 'runtime'),
                        RUSHDINO_PORT=str(port), TARGET_DIR=str(self.root / 'target'))
        self.stub('bin/cargo', 'echo "{\\"target_directory\\":\\"$TARGET_DIR\\"}"\n')
        self.stub('scripts/dev-build.sh', 'echo backend-build >> "$LOG"\n[ ! -f fail-build ]\n')
        self.stub('bin/bun', '''if [ "$2" = build ]; then
  echo web-build >> "$LOG"
  exit "${FAIL_WEB:-0}"
fi
exec python3 web-stub.py "$@"
''')
        (self.root / 'web/web-stub.py').write_text('''import os, signal, sys, time
with open(os.environ['LOG'], 'a') as log:
    log.write('web:' + ' '.join(sys.argv[1:]) + '\\n')
    log.write('gateway:' + os.environ.get('RUSHDINO_WEB_PORT', 'default') + '\\n')
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
while True: time.sleep(.1)
''')
        (self.root / 'runtime').mkdir()
        (self.root / 'runtime/credentials.toml').write_text('api_secret = "0011aabb"\n')
        self.stub('target/debug/rushdino-server', '''import json, os
from http.server import BaseHTTPRequestHandler, HTTPServer
with open(os.environ['LOG'], 'a') as log:
    log.write(f"backend:{os.getpid()}:{os.environ['RUSHDINO_HOME']}:{os.environ['RUSHDINO_WEB__ENABLED']}\\n")
class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"status":"ok"}')
    def do_POST(self):
        assert self.path == '/api/web/launch-tokens'
        assert self.headers['authorization'].startswith('HMAC-SHA256 ')
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"token":"rdlt_stub"}')
    def log_message(self, *_): pass
HTTPServer(('127.0.0.1', int(os.environ['RUSHDINO_PORT'])), Handler).serve_forever()
''', python=True)

    def stub(self, name, body, python=False):
        path = self.root / name
        path.write_text(('#!/usr/bin/env python3\n' if python else '#!/bin/sh\n') + body)
        path.chmod(0o755)

    def events(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def wait_for(self, predicate, process):
        deadline = time.monotonic() + 15
        while not predicate(self.events()):
            if process.poll() is not None or time.monotonic() > deadline:
                self.fail(f'Launcher exited/timed out: {process.poll()}, events={self.events()}')
            time.sleep(.05)

    def run_launcher(self, *args):
        result = subprocess.run(['bash', 'scripts/build-and-run.sh', *args], cwd=self.root,
                                env=self.env, capture_output=True, text=True)
        return result, self.events()

    def test_dev_defaults_to_existing_user_home(self):
        self.env.pop('RUSHDINO_HOME')
        self.env['RUSHDINO_WEB_PORT'] = '5283'
        self.env['HOME'] = str(self.root / 'user')
        home = Path(self.env['HOME']) / '.rushdino'
        home.mkdir(parents=True)
        credentials = home / 'credentials.toml'
        credentials.write_text('api_secret = "0011aabb"\n')
        with (self.root / 'output').open('w') as output:
            process = subprocess.Popen(['bash', 'scripts/build-and-run.sh'], cwd=self.root,
                                       env=self.env, stdout=output, stderr=subprocess.STDOUT)
            try:
                self.wait_for(lambda rows: 'web:run dev' in rows, process)
                backend = next(row.split(':') for row in self.events() if row.startswith('backend:'))
                self.assertEqual(backend[2], str(home))
                self.assertIn('gateway:5283', self.events())
                self.assertEqual(credentials.read_text(), 'api_secret = "0011aabb"\n')
                deadline = time.monotonic() + 15
                while '/?launch=rdlt_stub' not in (self.root / 'output').read_text():
                    if process.poll() is not None or time.monotonic() > deadline:
                        self.fail('Launcher did not print a launch link')
                    time.sleep(.05)
            finally:
                process.terminate()
                process.wait(timeout=15)
        self.assertIn('/?launch=rdlt_stub', (self.root / 'output').read_text())

    def test_dev_keeps_web_alive_and_restarts_only_backend_for_rust_changes(self):
        with (self.root / 'output').open('w') as output:
            process = subprocess.Popen(['bash', 'scripts/dev-watch.sh'], cwd=self.root,
                                       env=self.env, stdout=output, stderr=subprocess.STDOUT)
            try:
                self.wait_for(lambda rows: 'web:run dev' in rows, process)
                initial = self.events()
                self.assertEqual(initial[0], 'backend-build')
                self.assertEqual(len(initial), 4, initial)
                self.assertEqual(initial[3], 'gateway:5183', 'Stable gateway port preserves browser cookies')
                (self.root / 'web/src/change.ts').write_text('export const changed = true;')
                time.sleep(1)
                self.assertEqual(self.events(), initial, 'Web edits must use HMR without rebuilding Rust')
                (self.root / 'fail-build').touch()
                self.source.write_text('// failed Rust change\n')
                self.wait_for(lambda rows: rows.count('backend-build') == 2, process)
                time.sleep(.5)
                self.assertEqual(len(self.events()), 5, 'Failed builds must keep both services running')
                os.kill(int(initial[1].split(':')[1]), 0)
                (self.root / 'fail-build').unlink()
                self.source.write_text('// repaired Rust change\n')
                self.wait_for(lambda rows: len([row for row in rows if row.startswith('backend:')]) == 2, process)
                rows = self.events()
                self.assertEqual(rows.count('web:run dev'), 1, rows)
                backend_rows = [row.split(':') for row in rows if row.startswith('backend:')]
                self.assertNotEqual(backend_rows[0][1], backend_rows[1][1])
                self.assertEqual(backend_rows[0][2:], [self.env['RUSHDINO_HOME'], 'false'])
                self.assertEqual(backend_rows[0][2:], backend_rows[1][2:])
            finally:
                process.terminate()
                process.wait(timeout=15)
            for row in self.events():
                if row.startswith('backend:'):
                    with self.assertRaises(ProcessLookupError):
                        os.kill(int(row.split(':')[1]), 0)
            output = (self.root / 'output').read_text()
            self.assertEqual(process.returncode, 0, output)
            self.assertIn('/?launch=rdlt_stub', output, 'the launcher prints a one-time launch link')

    def test_build_does_not_launch_and_web_failure_stops_backend_build(self):
        result, rows = self.run_launcher('build')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(rows, ['web-build', 'backend-build'])
        self.log.unlink()
        self.env['FAIL_WEB'] = '7'
        result, rows = self.run_launcher('build')
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(rows, ['web-build'])

    def test_unknown_mode_fails_before_building(self):
        result, rows = self.run_launcher('nonsense')
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(rows, [])

    def test_native_requires_explicit_selection(self):
        self.stub('scripts/build-macos.sh', 'echo "native:$*" >> "$LOG"\n')
        result, rows = self.run_launcher('--macos', 'smoke')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(rows, ['native:smoke'])
