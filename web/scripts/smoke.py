#!/usr/bin/env python3
"""Run browser contracts against a real Rust runtime with controlled LLM transport."""
import importlib.util
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('benchmark_fixture', ROOT / 'scripts/benchmark.py')
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


class BrowserLlm(fixture.MockUpstreamHandler):
    def do_POST(self):
        if self.path.split('?')[0] != '/v1/chat/completions':
            return self._unhandled()
        payload = json.loads(self._body())
        messages = payload.get('messages', [])
        last_user = max((i for i, m in enumerate(messages) if m.get('role') == 'user'), default=-1)
        content = str(messages[last_user].get('content', '')) if last_user >= 0 else ''
        answered = any(m.get('role') == 'tool' for m in messages[last_user + 1:])
        if 'web-smoke-scroll' in content:
            time.sleep(1)
        if 'web-smoke-cancel' in content:
            time.sleep(10)
        project_tool = None
        if 'web-smoke-project-documents-draft' in content and not answered:
            project_tool = {
                'name': 'spec',
                'arguments': {
                    'action': 'draft',
                    'slug': 'browser-access',
                    'title': 'Browser access review',
                    'content': (
                        '# Browser access review\n\n'
                        '## Goal\n'
                        'Operators can inspect saved Project documents. '
                        'web-smoke-spec-content-731\n\n'
                        '## Scope\n'
                        'Read-only browser access to a Project upload.\n\n'
                        '## Acceptance criteria\n'
                        '- AC-1: An operator can open saved extracted text.\n'
                    ),
                },
            }
        elif 'web-smoke-project-documents-revision-two' in content and not answered:
            project_tool = {
                'name': 'spec',
                'arguments': {
                    'action': 'draft',
                    'slug': 'browser-access',
                    'content': (
                        '# Browser access review\n\n'
                        '## Goal\n'
                        'Operators can inspect saved Project documents. '
                        'web-smoke-spec-content-731\n\n'
                        '## Scope\n'
                        'Read-only browser access to a Project upload.\n\n'
                        '## Acceptance criteria\n'
                        '- AC-1: An operator can open saved extracted text.\n'
                        '- AC-2: A reviewer can compare proposals with the approved revision.\n'
                    ),
                },
            }
        elif 'web-smoke-project-documents-submit' in content and not answered:
            project_tool = {
                'name': 'spec',
                'arguments': {'action': 'submit', 'slug': 'browser-access'},
            }
        if project_tool:
            delta = {
                'tool_calls': [{
                    'index': 0,
                    'id': 'smoke-project-documents-' + str(time.time_ns()),
                    'type': 'function',
                    'function': {
                        'name': project_tool['name'],
                        'arguments': json.dumps(project_tool['arguments']),
                    },
                }]
            }
            finish = 'tool_calls'
        elif 'web-smoke-question' in content and not answered:
            delta = {'tool_calls': [{'index': 0, 'id': 'smoke-question-tool', 'type': 'function', 'function': {'name': 'request_user_input', 'arguments': json.dumps({'kind': 'question', 'prompt': 'Which smoke option?', 'name': 'answer', 'type': 'text', 'required': True})}}]}
            finish = 'tool_calls'
        else:
            delta = {'content': 'Smoke answer received.' if answered else 'Local web smoke reply.'}
            finish = 'stop'
        chunk = {'choices': [{'index': 0, 'delta': delta, 'finish_reason': finish}], 'usage': {'prompt_tokens': 40, 'completion_tokens': 5, 'total_tokens': 45}}
        body = ('data: %s\n\ndata: [DONE]\n\n' % json.dumps(chunk)).encode()
        try:
            self._reply(200, body, 'text/event-stream')
        except (BrokenPipeError, ConnectionResetError):
            pass


def free_port():
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        return listener.getsockname()[1]


def ready(url, process):
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError('Local process exited during startup; see smoke logs')
        try:
            with urllib.request.urlopen(url, timeout=1) as response:
                if response.status == 200:
                    return
        except OSError:
            time.sleep(0.1)
    raise RuntimeError('Local server did not become ready')


def main():
    binary = Path(os.environ.get('RUSHDINO_WEB_SMOKE_BINARY', ROOT / 'target/debug/rushdino-server'))
    if not binary.is_file():
        raise RuntimeError('Build the Rust server first: cargo build -p rushdino-server')
    evidence = Path(tempfile.mkdtemp(prefix='rushdino-web-evidence-'))
    processes = []
    with tempfile.TemporaryDirectory(prefix='rushdino-web-smoke-') as temporary:
        parent = Path(temporary)
        upstream = fixture.MockUpstream(evidence / 'llm.log')
        upstream.RequestHandlerClass = BrowserLlm
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        backend_port, web_port = free_port(), free_port()
        home = fixture.make_home(parent, backend_port, upstream.base_url)
        if '--model-choice' in sys.argv:
            config_path = home / 'config.toml'
            config_path.write_text(config_path.read_text().replace('provider_kind = "ollama"', 'provider_kind = "openai"').replace('auth_method = "none"', 'auth_method = "apikey"').replace(f'base_url = "{upstream.base_url}"', f'base_url = "{upstream.base_url}/v1"'))
            with (home / 'credentials.toml').open('a') as credentials:
                credentials.write('\n[profiles.benchmark]\napi_key = "sk-benchmark"\n')
        env = {key: value for key, value in os.environ.items() if not key.startswith('RUSHDINO_') and key != 'RUSH_DINO_API_SECRET'}
        env.update(RUSHDINO_HOME=str(home), RUSHDINO_ASSETS_BASE=upstream.base_url + '/assets', RUST_LOG='info')
        try:
            with open(evidence / 'server.log', 'w') as backend_log, open(evidence / 'gateway.log', 'w') as gateway_log:
                backend = subprocess.Popen([str(binary)], env=env, cwd=ROOT, stdout=backend_log, stderr=subprocess.STDOUT)
                processes.append(backend)
                ready(f'http://127.0.0.1:{backend_port}/healthz', backend)
                env.update(RUSHDINO_SERVER_URL=f'http://127.0.0.1:{backend_port}', RUSHDINO_WEB_PORT=str(web_port))
                frontend_port = free_port() if '--dev' in sys.argv else web_port
                env['RUSHDINO_WEB_VITE_PORT'] = str(frontend_port)
                entrypoint = 'scripts/dev.mjs' if '--dev' in sys.argv else 'server.mjs'
                gateway = subprocess.Popen(['node', entrypoint], env=env, cwd=ROOT / 'web', stdout=gateway_log, stderr=subprocess.STDOUT)
                processes.append(gateway)
                ready(f'http://127.0.0.1:{frontend_port}/healthz', gateway)
                if '--inspect' in sys.argv:
                    print(f'Inspect URL: http://127.0.0.1:{frontend_port}', flush=True)
                    time.sleep(600)
                    return
                browser_host = 'localhost' if '--localhost' in sys.argv else '127.0.0.1'
                browser_args = ['node', 'scripts/smoke-browser.mjs', f'http://{browser_host}:{frontend_port}', str(evidence)]
                if '--model-choice' in sys.argv:
                    browser_args.append('--model-choice')
                if '--project-documents' in sys.argv:
                    browser_args.append('--project-documents')
                if '--scroll' in sys.argv:
                    browser_args.append('--scroll')
                result = subprocess.run(browser_args, cwd=ROOT / 'web')
                if result.returncode:
                    raise RuntimeError('Browser smoke failed; see ' + str(evidence))
        finally:
            for process in reversed(processes):
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            upstream.shutdown()
            upstream.server_close()
            upstream.log.close()
    print('Browser smoke evidence:', evidence)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
