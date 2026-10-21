"""Own the backend watcher and the persistent Bun/Vite development process."""
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import URLError
from urllib.request import ProxyHandler, build_opener

ROOT = Path(__file__).resolve().parents[1]
processes = {}
stopping = False


class Stopped(Exception):
    pass


def on_signal(signum, frame):
    global stopping
    stopping = True


def snapshot():
    paths = [ROOT / name for name in (
        'Cargo.toml', 'Cargo.lock', '.cargo/config.toml',
        'rust-toolchain.toml', 'rust-toolchain',
    )]
    for name in ('crates', 'scripts/headless-js-worker'):
        for directory, subdirs, names in os.walk(ROOT / name):
            subdirs[:] = [name for name in subdirs if name not in ('target', 'node_modules', '__pycache__')]
            paths.extend(Path(directory) / name for name in names)
    result = {}
    for path in paths:
        try:
            result[str(path)] = path.stat().st_mtime_ns
        except FileNotFoundError:
            pass
    return result


def start(role, args, env, cwd=ROOT):
    processes[role] = subprocess.Popen(args, cwd=cwd, env=env, start_new_session=True)
    return processes[role]


def stop(role):
    child = processes.pop(role, None)
    if child is None:
        return
    try:
        os.killpg(child.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        child.wait(timeout=10)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        child.wait()


def pause():
    if stopping:
        raise Stopped()
    web = processes.get('web')
    if web is not None and web.poll() is not None:
        raise RuntimeError(f'Web development process exited ({web.returncode})')
    time.sleep(.1)


def build_backend(env):
    child = start('build', ['./scripts/dev-build.sh'], env)
    try:
        while child.poll() is None:
            pause()
        return child.returncode == 0
    finally:
        stop('build')


def start_backend(binary, env, url):
    child = start('backend', [str(binary)], env)
    deadline = time.monotonic() + 60
    opener = build_opener(ProxyHandler({}))
    while time.monotonic() < deadline:
        if child.poll() is not None:
            raise RuntimeError(f'Backend exited ({child.returncode})')
        try:
            with opener.open(f'{url}/healthz', timeout=.5) as response:
                if response.status == 200:
                    return
        except (URLError, TimeoutError):
            pass
        pause()
    raise RuntimeError('Backend did not become healthy within 60 seconds')


def main():
    os.chdir(ROOT)
    signal.signal(signal.SIGINT, on_signal)
    signal.signal(signal.SIGTERM, on_signal)
    env = dict(os.environ)
    env['RUSHDINO_HOME'] = env.get('RUSHDINO_HOME') or tempfile.mkdtemp(prefix='rushdino-dev.', dir='/tmp')
    port = int(env.get('RUSHDINO_PORT', '28847'))
    if not 1 <= port <= 65535:
        raise ValueError('RUSHDINO_PORT must be between 1 and 65535 for development')
    if not env.get('RUSHDINO_WEB_PORT'):
        with socket.socket() as listener:
            listener.bind(('127.0.0.1', 0))
            env['RUSHDINO_WEB_PORT'] = str(listener.getsockname()[1])
    url = f'http://127.0.0.1:{port}'
    env.update(RUSHDINO_HOST='127.0.0.1', RUSHDINO_PORT=str(port),
               RUSHDINO_WEB__ENABLED='false', RUSHDINO_SERVER_URL=url)
    print(f"Runtime home: {env['RUSHDINO_HOME']}")
    print(f"Web development: http://127.0.0.1:{env.get('RUSHDINO_WEB_VITE_PORT', '5173')}")
    print('Watching Rust build inputs; frontend changes use Vite HMR.')
    previous = snapshot()
    if not build_backend(env):
        raise RuntimeError('Initial backend build failed')
    metadata = subprocess.check_output(
        ['cargo', 'metadata', '--no-deps', '--format-version', '1'], cwd=ROOT, env=env, text=True,
    )
    binary = Path(json.loads(metadata)['target_directory']) / 'debug/rushdino-server'
    start_backend(binary, env, url)
    start('web', ['bun', 'run', 'dev'], env, ROOT / 'web')
    while True:
        pause()
        backend = processes['backend']
        if backend.poll() is not None:
            raise RuntimeError(f'Backend exited ({backend.returncode})')
        current = snapshot()
        if current != previous:
            previous = current
            print('Rust inputs changed; rebuilding backend...')
            if build_backend(env):
                stop('backend')
                if stopping:
                    raise Stopped()
                start_backend(binary, env, url)
                print('Backend restarted; web development process stayed running.')
            else:
                print('Backend build failed; keeping the running backend. Waiting for Rust changes.', file=sys.stderr)
        time.sleep(.4)


if __name__ == '__main__':
    code = 0
    try:
        main()
    except Stopped:
        pass
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f'Development launcher: {error}', file=sys.stderr)
        code = 1
    finally:
        for role in ('build', 'web', 'backend'):
            stop(role)
    sys.exit(code)
