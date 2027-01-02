import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time
import unittest


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts' / 'run.sh'


class DevScriptTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        (self.root / 'scripts').mkdir()
        (self.root / 'crates' / 'desktop').mkdir(parents=True)
        (self.root / 'target' / 'debug').mkdir(parents=True)
        (self.root / 'bin').mkdir()
        (self.root / 'home').mkdir()

        self.script = self.root / 'scripts' / 'run.sh'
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
        self.env.pop('RUSH_DINO_API_SECRET', None)
        self.env.pop('RUSHDINO_PORT', None)
        self.env.pop('RUSHDINO_SERVER_BIN', None)
        self.env.pop('RUSHDINO_DEV_ENV', None)
        self.env.pop('RUSHDINO_HOME', None)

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

    def test_server_once_writes_env_and_reuses_secret_until_reset(self):
        dev_env = self.root / 'tmp' / 'custom-dev.env'
        self.env['RUSHDINO_DEV_ENV'] = str(dev_env)

        self._write_stub(
            'cargo',
            f'''echo "cargo:$PWD:$*" >> "$LOG"
if [[ "${{1:-}}" == "build" ]]; then
  cat > "{self.root}/target/debug/rushdino" <<'SRV'
#!/usr/bin/env bash
echo "server:$RUSHDINO_HOST:$RUSHDINO_PORT:$RUSH_DINO_API_SECRET:$*" >> "$LOG"
SRV
  chmod +x "{self.root}/target/debug/rushdino"
fi
exit 0
''',
        )

        first = subprocess.run(
            ['bash', str(self.script), '--server', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(first.returncode, 0, first.stderr + first.stdout)
        self.assertTrue(dev_env.exists())
        first_env = dict(
            line.split('=', 1) for line in dev_env.read_text().splitlines() if '=' in line
        )
        self.assertEqual(first_env.get('RUSHDINO_URL'), 'http://127.0.0.1:28848')
        secret1 = first_env.get('RUSH_DINO_API_SECRET', '')
        self.assertEqual(len(secret1), 64)

        events = self.log.read_text().splitlines()
        self.assertIn(f"cargo:{self.root}:build -p rushdino-cli --bin rushdino", events)
        self.assertIn(f"server:127.0.0.1:28848:{secret1}:start --foreground", events)

        second = subprocess.run(
            ['bash', str(self.script), '--server', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(second.returncode, 0, second.stderr + second.stdout)
        second_env = dict(
            line.split('=', 1) for line in dev_env.read_text().splitlines() if '=' in line
        )
        self.assertEqual(second_env.get('RUSH_DINO_API_SECRET'), secret1)

        reset = subprocess.run(
            ['bash', str(self.script), '--server', '--once', '--reset'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(reset.returncode, 0, reset.stderr + reset.stdout)
        reset_env = dict(
            line.split('=', 1) for line in dev_env.read_text().splitlines() if '=' in line
        )
        secret3 = reset_env.get('RUSH_DINO_API_SECRET', '')
        self.assertEqual(len(secret3), 64)
        self.assertNotEqual(secret3, secret1)

    def test_desktop_once_reads_dev_env_without_building_server(self):
        dev_env = self.root / 'tmp' / 'rushdino-dev-server.env'
        dev_env.write_text(
            'RUSHDINO_URL=http://127.0.0.1:28848\n'
            'RUSH_DINO_API_SECRET=deadbeef0123456789\n'
        )
        self.env['RUSHDINO_DEV_ENV'] = str(dev_env)

        self._write_stub(
            'cargo',
            'echo "cargo:$PWD:$*:url=${RUSHDINO_URL:-}:secret=${RUSH_DINO_API_SECRET:-}" >> "$LOG"\nexit 0\n',
        )

        result = subprocess.run(
            ['bash', str(self.script), '--desktop', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        events = self.log.read_text().splitlines()
        self.assertFalse(any(':build ' in line for line in events), events)
        self.assertIn(
            f"cargo:{self.root / 'crates' / 'desktop'}:run:url=http://127.0.0.1:28848:secret=deadbeef0123456789",
            events,
        )

    def test_desktop_once_fails_clearly_without_server_env(self):
        result = subprocess.run(
            ['bash', str(self.script), '--desktop', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('--server', result.stderr)

    def test_rejects_server_and_desktop_flags_together(self):
        result = subprocess.run(
            ['bash', str(self.script), '--server', '--desktop', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('cannot be combined', result.stderr)

    def test_server_does_not_inherit_remote_target_env_vars(self):
        dev_env = self.root / 'tmp' / 'server-env.env'
        self.env['RUSHDINO_DEV_ENV'] = str(dev_env)
        self.env['RUSHDINO_URL'] = 'https://remote.example'
        self.env['RUSHDINO_SERVER'] = 'remote'

        self._write_stub(
            'cargo',
            f'''echo "cargo:$PWD:$*:url=${{RUSHDINO_URL:-}}:server=${{RUSHDINO_SERVER:-}}" >> "$LOG"
if [[ "${{1:-}}" == "build" ]]; then
  cat > "{self.root}/target/debug/rushdino" <<'SRV'
#!/usr/bin/env bash
echo "server:url=${{RUSHDINO_URL:-}}:server=${{RUSHDINO_SERVER:-}}:$*" >> "$LOG"
SRV
  chmod +x "{self.root}/target/debug/rushdino"
fi
exit 0
''',
        )

        server_only = subprocess.run(
            ['bash', str(self.script), '--server', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(server_only.returncode, 0, server_only.stderr + server_only.stdout)
        saved_env = dict(
            line.split('=', 1) for line in dev_env.read_text().splitlines() if '=' in line
        )
        self.assertEqual(saved_env.get('RUSHDINO_URL'), 'http://127.0.0.1:28848')
        events = self.log.read_text().splitlines()
        self.assertIn('server:url=:server=:start --foreground', events)

        self.log.write_text('')
        (self.root / 'target' / 'debug' / 'rushdino').unlink(missing_ok=True)
        combined_env = self.env.copy()
        combined_env.pop('RUSHDINO_URL', None)
        combined_env['RUSHDINO_SERVER'] = 'remote'
        server_pid_file = self.root / 'server.pid'
        combined_env['SERVER_PID_FILE'] = str(server_pid_file)
        self._write_stub('curl', '[[ -s "$SERVER_PID_FILE" ]]\n')
        self._write_stub(
            'cargo',
            f'''echo "cargo:$PWD:$*:url=${{RUSHDINO_URL:-}}:server=${{RUSHDINO_SERVER:-}}" >> "$LOG"
if [[ "${{1:-}}" == "build" ]]; then
  cat > "{self.root}/target/debug/rushdino" <<'SRV'
#!/usr/bin/env bash
echo "server:url=${{RUSHDINO_URL:-}}:server=${{RUSHDINO_SERVER:-}}:$*" >> "$LOG"
echo $$ > "$SERVER_PID_FILE"
trap 'exit 0' TERM INT
while true; do sleep 0.2; done
SRV
  chmod +x "{self.root}/target/debug/rushdino"
fi
exit 0
''',
        )

        combined = subprocess.run(
            ['bash', str(self.script), '--once'],
            cwd=self.root,
            env=combined_env,
            capture_output=True,
            text=True,
            timeout=15,
        )
        self.assertEqual(combined.returncode, 0, combined.stderr + combined.stdout)
        combined_events = self.log.read_text().splitlines()
        self.assertIn('server:url=:server=:start --foreground', combined_events)
        desktop_events = [
            line
            for line in combined_events
            if line.startswith(f"cargo:{self.root / 'crates' / 'desktop'}:run:url=http://127.0.0.1:")
        ]
        self.assertTrue(desktop_events, combined_events)

    def test_desktop_reload_survives_cleanup_failure_and_preserves_arguments(self):
        self._write_stub('cargo-watch', 'exit 0')
        self._write_stub('cargo', """
if [[ "$1" == watch ]]; then
  while [[ "$1" != -s ]]; do shift; done
  /bin/sh -c "$2"
else
  [[ "$1" == run && "$2" == --config && "$3" == *--launch-built-desktop* ]]
  echo built >> "$LOG"
  shift 3
  exec bash ../../scripts/run.sh --launch-built-desktop app "$@"
fi
""")
        self._write_stub('app', 'printf "%s\\n" "$@" >> "$LOG"')
        args = ['--', 'title with spaces', '$(echo literal)']
        result = subprocess.run(
            ['bash', str(self.script), '--desktop', '--pair', *args], cwd=self.root,
            env={**self.env, 'SCCACHE_CACHE_SIZE': '3G'}, text=True, capture_output=True,
            timeout=10,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        expected = ['built', *args]
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            if self.log.read_text().splitlines() == expected:
                break
            time.sleep(0.05)
        self.assertEqual(self.log.read_text().splitlines(), expected)

    def test_server_watch_builds_then_execs_only_on_success(self):
        self._write_stub('cargo-watch', 'exit 0')
        self._write_stub('cargo', """
if [[ "$1" == watch ]]; then
  while [[ "$1" != -s ]]; do shift; done
  WATCHING=1 /bin/sh -c "$2"
elif [[ "${WATCHING:-}" == 1 ]]; then
  echo build >> "$LOG"
  exit "${BUILD_STATUS:-0}"
fi
""")
        self._write_stub('../target/debug/rushdino', 'echo start >> "$LOG"')
        for status, expected in [(0, ['build', 'start']), (101, ['build'])]:
            self.log.write_text('')
            result = subprocess.run(
                ['bash', str(self.script), '--server'], cwd=self.root,
                env={**self.env, 'BUILD_STATUS': str(status)}, capture_output=True, timeout=10,
            )
            self.assertEqual(result.returncode, status, result.stderr)
            self.assertEqual(self.log.read_text().splitlines(), expected)

    def test_desktop_watch_skips_clear_screen_without_tty(self):
        dev_env = self.root / 'tmp' / 'rushdino-dev-server.env'
        dev_env.write_text(
            'RUSHDINO_URL=http://127.0.0.1:28848\n'
            'RUSH_DINO_API_SECRET=deadbeef0123456789\n'
        )
        self.env['RUSHDINO_DEV_ENV'] = str(dev_env)
        self.env.pop('TERM', None)

        self._write_stub('cargo-watch', 'exit 0\n')
        self._write_stub(
            'cargo',
            'echo "cargo:$*" >> "$LOG"\nexit 0\n',
        )

        result = subprocess.run(
            ['bash', str(self.script), '--desktop'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        events = self.log.read_text().splitlines()
        watch_calls = [line for line in events if line.startswith('cargo:watch ')]
        self.assertEqual(len(watch_calls), 1, events)
        self.assertNotIn(' -c ', f'{watch_calls[0]} ')
        self.assertIn('-w ../../landing/public/logos ', watch_calls[0])
        self.assertIn('-w ../../landing/public/app-icon.png ', watch_calls[0])

    def test_desktop_watch_keeps_previous_app_until_next_build_succeeds(self):
        pid_file = self.root / 'tmp' / 'desktop.pid'
        ready_file = self.root / 'tmp' / 'ready'
        app = self._write_stub(
            'mock-app',
            '''label="$1"
echo "start:$label:$$" >> "$LOG"
echo "$label:$$" >> "$READY"
trap 'echo "stop:$label:$$" >> "$LOG"; exit 0' TERM
while true; do sleep 0.05; done
''',
        )
        env = {
            **self.env,
            'RUSHDINO_DESKTOP_PID_FILE': str(pid_file),
            'READY': str(ready_file),
        }

        try:
            first = subprocess.run(
                ['bash', str(self.script), '--launch-built-desktop', str(app), 'v1'],
                cwd=self.root,
                env=env,
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertEqual(first.returncode, 0, first.stderr)
            pid1 = int(pid_file.read_text().strip())

            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                if ready_file.exists() and f'v1:{pid1}' in ready_file.read_text():
                    break
                time.sleep(0.05)
            # First app stays alive in its own session after the runner exits.
            os.kill(pid1, 0)

            second = subprocess.run(
                ['bash', str(self.script), '--launch-built-desktop', str(app), 'v2'],
                cwd=self.root,
                env=env,
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertEqual(second.returncode, 0, second.stderr)
            pid2 = int(pid_file.read_text().strip())
            self.assertNotEqual(pid1, pid2)

            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                if ready_file.exists() and f'v2:{pid2}' in ready_file.read_text():
                    break
                time.sleep(0.05)
            with self.assertRaises(ProcessLookupError):
                os.kill(pid1, 0)
            os.kill(pid2, 0)
            events = self.log.read_text().splitlines()
            self.assertIn(f'start:v1:{pid1}', events)
            self.assertIn(f'stop:v1:{pid1}', events)
            self.assertIn(f'start:v2:{pid2}', events)
        finally:
            if pid_file.exists():
                raw = pid_file.read_text().strip()
                if raw.isdigit():
                    pid = int(raw)
                    try:
                        os.killpg(pid, 15)
                    except ProcessLookupError:
                        pass
                    deadline = time.monotonic() + 3
                    while time.monotonic() < deadline:
                        try:
                            os.killpg(pid, 0)
                            time.sleep(0.05)
                        except ProcessLookupError:
                            break

    def test_fast_flag_enables_incremental_and_disables_sccache(self):
        dev_env = self.root / 'tmp' / 'rushdino-dev-server.env'
        dev_env.write_text(
            'RUSHDINO_URL=http://127.0.0.1:28848\n'
            'RUSH_DINO_API_SECRET=deadbeef0123456789\n'
        )
        env = {**self.env, 'RUSHDINO_DEV_ENV': str(dev_env)}
        env.pop('CARGO_INCREMENTAL', None)
        env['RUSTC_WRAPPER'] = 'sccache'
        self._write_stub(
            'cargo',
            'echo "inc=${CARGO_INCREMENTAL:-unset}:wrap=${RUSTC_WRAPPER-unset}" >> "$LOG"\nexit 0\n',
        )

        normal = subprocess.run(
            ['bash', str(self.script), '--desktop', '--once'],
            cwd=self.root,
            env=env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(normal.returncode, 0, normal.stderr)
        fast = subprocess.run(
            ['bash', str(self.script), '--desktop', '--once', '--fast'],
            cwd=self.root,
            env=env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(fast.returncode, 0, fast.stderr)
        self.assertEqual(
            [line for line in self.log.read_text().splitlines() if line.startswith('inc=')],
            ['inc=unset:wrap=sccache', 'inc=1:wrap='],
        )

    def test_clean_db_runs_dev_mode_and_clears_watched_db(self):
        # --desktop --clean-db must fail clearly because no server is started.
        bad = subprocess.run(
            ['bash', str(self.script), '--desktop', '--clean-db', '--once'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn('--clean-db', bad.stderr)

        # --server --once --clean-db launches `rushdino dev --fresh`.
        self._write_stub(
            'cargo',
            f'''if [[ "${{1:-}}" == "build" ]]; then
  cat > "{self.root}/target/debug/rushdino" <<'SRV'
#!/usr/bin/env bash
echo "server:$*" >> "$LOG"
SRV
  chmod +x "{self.root}/target/debug/rushdino"
fi
exit 0
''',
        )
        once = subprocess.run(
            ['bash', str(self.script), '--server', '--once', '--clean-db'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(once.returncode, 0, once.stderr + once.stdout)
        self.assertIn('server:dev --fresh', self.log.read_text().splitlines())

        # Watched --server --clean-db wipes existing sessions.db* upfront and runs `dev` in watch loop.
        self.log.write_text('')
        db_dir = self.root / 'home' / '.rushdino'
        db_dir.mkdir(parents=True, exist_ok=True)
        for name in ('sessions.db', 'sessions.db-wal', 'sessions.db-shm'):
            (db_dir / name).write_text('stale')
        self._write_stub('cargo-watch', 'exit 0')
        self._write_stub(
            'cargo',
            '''if [[ "$1" == watch ]]; then
  while [[ "$1" != -s ]]; do shift; done
  /bin/sh -c "$2"
fi
exit 0
''',
        )
        watched = subprocess.run(
            ['bash', str(self.script), '--server', '--clean-db'],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(watched.returncode, 0, watched.stderr + watched.stdout)
        for name in ('sessions.db', 'sessions.db-wal', 'sessions.db-shm'):
            self.assertFalse((db_dir / name).exists(), name)
        self.assertIn('server:dev', self.log.read_text().splitlines())


if __name__ == '__main__':
    unittest.main()
