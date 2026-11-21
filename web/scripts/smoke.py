#!/usr/bin/env python3
"""Run browser contracts against a real Rust runtime with controlled LLM transport."""
import importlib.util
import json
import os
from pathlib import Path
import socket
import sqlite3
from datetime import datetime, timedelta, timezone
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
    def do_GET(self):
        path = self.path.split('?')[0]
        if path == '/v1/models':
            body = json.dumps({'data': [
                {'id': 'vendor/smoke-paid', 'name': 'Smoke Paid',
                 'pricing': {'prompt': '0.001', 'completion': '0.002'}},
                {'id': 'stealth/smoke-free', 'name': 'Smoke Free',
                 'created': int(time.time()) - 60,
                 'pricing': {'prompt': '0', 'completion': '0'},
                 'architecture': {'output_modalities': ['text']}},
            ]}).encode()
            return self._reply(200, body, 'application/json')
        return super().do_GET()

    def do_POST(self):
        path = self.path.split('?')[0]
        if path not in ('/v1/chat/completions', '/v1/responses'):
            return self._unhandled()
        responses = path == '/v1/responses'
        payload = json.loads(self._body())
        if responses:
            messages = []
            for item in payload.get('input', []):
                if item.get('type') == 'function_call_output':
                    messages.append({'role': 'tool', 'content': item.get('output', '')})
                elif item.get('role'):
                    content = item.get('content', '')
                    if isinstance(content, list):
                        content = ''.join(part.get('text', '') for part in content)
                    messages.append({'role': item['role'], 'content': content})
        else:
            messages = payload.get('messages', [])
        last_user = max((i for i, m in enumerate(messages) if m.get('role') == 'user'), default=-1)
        content = str(messages[last_user].get('content', '')) if last_user >= 0 else ''
        answered = any(m.get('role') == 'tool' for m in messages[last_user + 1:])
        system = str(messages[0].get('content', '')) if messages else ''
        if 'web-smoke-scroll' in content:
            time.sleep(1)
        if 'web-smoke-cancel' in content:
            time.sleep(10)
        if 'web-smoke-steering-start' in content:
            if answered:
                time.sleep(6)
                delta = {'content': 'STALE steering fallback must not be published'}
                finish = 'stop'
            else:
                delta = {'tool_calls': [{'index': 0, 'id': f'steering-progress-{time.time_ns()}', 'type': 'function', 'function': {'name': 'send_user', 'arguments': json.dumps({'text': 'Progress delivered before steering or Stop.'})}}]}
                finish = 'tool_calls'
        elif 'web-smoke-steering-update' in content:
            if answered:
                delta, finish = {}, 'stop'
            else:
                time.sleep(2)
                count = sum(m.get('role') == 'user' and m.get('content') == content for m in messages)
                delta = {'tool_calls': [{'index': 0, 'id': f'steering-result-{time.time_ns()}', 'type': 'function', 'function': {'name': 'send_user', 'arguments': json.dumps({'text': f'Steering applied to {count} messages: {content}'})}}]}
                finish = 'tool_calls'
        elif 'web-smoke-question' in content and not answered:
            delta = {'tool_calls': [{'index': 0, 'id': 'smoke-question-tool', 'type': 'function', 'function': {'name': 'request_user_input', 'arguments': json.dumps({
                'kind': 'form', 'version': 1, 'title': 'Which smoke option?', 'columns': 2,
                'sections': [{'id': 'routing', 'title': 'Scope', 'description': 'Choose how to prepare documentation.'}, {'id': 'output', 'title': 'Output'}],
                'fields': [
                    {'name': 'answer', 'section': 'routing', 'label': 'Answer', 'type': 'select', 'required': True, 'choices': [{'label': 'Create documentation in the workspace and report its location', 'value': 'workspace'}, {'label': 'Review the existing documentation first', 'value': 'review'}]},
                    {'name': 'module', 'section': 'routing', 'label': 'Module', 'type': 'text', 'required': True, 'visibleWhen': {'field': 'answer', 'equals': 'workspace'}},
                    {'name': 'method', 'section': 'routing', 'label': 'Method', 'type': 'radio', 'required': True, 'defaultValue': 'auto', 'choices': [{'label': 'Automatic', 'value': 'auto'}, {'label': 'Manual', 'value': 'manual'}]},
                    {'name': 'topics', 'section': 'output', 'label': 'Topics', 'type': 'multiselect', 'required': True, 'defaultValue': ['glossary'], 'choices': [{'label': 'Glossary', 'value': 'glossary'}, {'label': 'Architecture decisions', 'value': 'adr'}]},
                    {'name': 'note', 'section': 'output', 'label': 'Note', 'type': 'text', 'required': True, 'minLength': 3},
                    {'name': 'due', 'section': 'output', 'label': 'Due date', 'type': 'date', 'required': True, 'defaultValue': '2026-10-09'},
                    {'name': 'count', 'section': 'output', 'label': 'Count', 'type': 'number', 'required': True, 'min': 1, 'max': 5, 'defaultValue': 2},
                    {'name': 'details', 'section': 'output', 'label': 'Details', 'type': 'textarea', 'maxLength': 120},
                    {'name': 'enabled', 'section': 'output', 'label': 'Enable notifications', 'type': 'boolean', 'required': True, 'defaultValue': False},
                    {'name': 'confirmed', 'section': 'output', 'label': 'Confirm scope', 'type': 'checkbox', 'required': True}
                ]
            })}}]}
            finish = 'tool_calls'
        elif 'web-smoke-selected-skill' in content:
            context = json.dumps(messages, ensure_ascii=False)
            version = 'v2' if 'skill-evidence-version-two-931' in context else 'v1' if 'skill-evidence-version-one-824' in context else 'missing'
            delta = {'content': 'Selected skill context: ' + version}
            finish = 'stop'
        else:
            delta = {'content': ('Smoke answer received. ' + json.dumps([m.get('content') for m in messages[last_user + 1:] if m.get('role') == 'tool'], ensure_ascii=False)) if answered else 'Local web smoke reply.'}
            finish = 'stop'
        chunk = {'choices': [{'index': 0, 'delta': delta, 'finish_reason': finish}], 'usage': {'prompt_tokens': 40, 'completion_tokens': 5, 'total_tokens': 45}}
        if 'web-smoke-context-unscaled' in content:
            chunk.pop('usage', None)
        body = self.stream_body(delta, chunk, responses, 'web-smoke-context-reported' in content)
        try:
            self._reply(200, body, 'text/event-stream')
        except (BrokenPipeError, ConnectionResetError):
            pass

    @staticmethod
    def stream_body(delta, chunk, responses, separate_usage=False):
        if responses:
            events = []
            for call in delta.get('tool_calls', []):
                item = {'type': 'function_call', 'id': 'item_' + call['id'],
                        'call_id': call['id'], 'name': call['function']['name'],
                        'arguments': call['function']['arguments']}
                events.extend([{'type': 'response.output_item.added', 'item': item},
                               {'type': 'response.output_item.done', 'item': item}])
            if delta.get('content'):
                events.append({'type': 'response.output_text.delta', 'delta': delta['content']})
            completed = {'type': 'response.completed', 'response': {'status': 'completed'}}
            if 'usage' in chunk:
                completed['response']['usage'] = {'input_tokens': chunk['usage']['prompt_tokens'],
                                                  'output_tokens': chunk['usage']['completion_tokens']}
            events.append(completed)
            return ''.join('data: %s\n\n' % json.dumps(event) for event in events).encode()
        if separate_usage:
            usage = chunk.pop('usage')
            return ('data: %s\n\ndata: %s\n\ndata: [DONE]\n\n' % (
                json.dumps(chunk), json.dumps({'choices': [], 'usage': usage})
            )).encode()
        return ('data: %s\n\ndata: [DONE]\n\n' % json.dumps(chunk)).encode()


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
    binary = Path(os.environ.get('RUSHDINO_WEB_SMOKE_BINARY', ROOT / 'target/debug/rushdino'))
    if not binary.is_file():
        raise RuntimeError('Build the Rust server first: cargo build -p rushdino-cli')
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
        credentials_path = home / 'credentials.toml'
        credentials_path.write_text(credentials_path.read_text().replace('openai_api_key = "sk-benchmark"\n', ''))
        if '--model-choice' in sys.argv or '--context' in sys.argv:
            selected_profile = 'benchmark'
        else:
            selected_profile = 'smoke-openai'
            with (home / 'config.toml').open('a') as config:
                config.write(
                    '\n[[profiles]]\n'
                    'id = "smoke-openai"\n'
                    'name = "Smoke OpenAI"\n'
                    'provider_kind = "openai"\n'
                    'auth_method = "apikey"\n'
                    'default_model = "gpt-6.1-terra"\n'
                    f'base_url = "{upstream.base_url}/v1"\n'
                )
            with (home / 'credentials.toml').open('a') as credentials:
                credentials.write('\n[profiles.smoke-openai]\napi_key = "sk-benchmark"\n')
        with (home / 'config.toml').open('a') as config:
            config.write(f'\n[chat_model_choice]\nprofile_id = "{selected_profile}"\nmodel = "gpt-6.1-terra"\n')
        env = {key: value for key, value in os.environ.items() if not key.startswith('RUSHDINO_') and key not in ('RUSH_DINO_API_SECRET', 'OPENAI_API_KEY')}
        env.update(RUSHDINO_HOME=str(home), RUSHDINO_ASSETS_BASE=upstream.base_url + '/assets', RUST_LOG='info')
        try:
            with open(evidence / 'server.log', 'w') as backend_log, open(evidence / 'gateway.log', 'w') as gateway_log:
                backend = subprocess.Popen([str(binary), 'start', '--foreground'], env=env, cwd=ROOT, stdout=backend_log, stderr=subprocess.STDOUT)
                processes.append(backend)
                ready(f'http://127.0.0.1:{backend_port}/healthz', backend)
                if '--updates' in sys.argv:
                    with sqlite3.connect(home / 'data.db') as db:
                        db.executemany(
                            'INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES(?,?,?,?,?)',
                            [(f'history-{i:03}', 'desktop', 'user' if i % 2 == 0 else 'assistant',
                              f'Historical message {i:03}: reviewing the Main chat implementation and its acceptance criteria.',
                              f'2026-11-01T10:{i // 60:02}:{i % 60:02}.000001Z') for i in range(250)],
                        )
                if '--tool-activity' in sys.argv:
                    now = datetime.now(timezone.utc).replace(minute=0, second=0, microsecond=0)
                    rows = []
                    for days, hours, tool, statuses in [
                        (0, 2, 'command', ['succeeded'] * 24 + ['failed'] * 2 + ['blocked', 'running']),
                        (1, 0, 'mcp_docs_search', ['succeeded'] * 4),
                        (6, 0, 'mcp_docs_search', ['succeeded'] + ['failed'] * 2),
                        (12, 0, 'archived_tool', ['succeeded']),
                    ]:
                        at = (now - timedelta(days=days, hours=hours)).isoformat()
                        for index, status in enumerate(statuses):
                            ident = f'activity-{len(rows)}'
                            duration_ms = None
                            if tool == 'command' and status in ('succeeded', 'failed'):
                                duration_ms = 0 if index == 0 else 12_000
                            elif tool == 'archived_tool':
                                duration_ms = 0
                            rows.append((ident, ident, 'main', 'fixture', 'fixture', 'core', tool, status, duration_ms, '', '', 'unavailable', at))
                    with sqlite3.connect(home / 'data.db') as db:
                        db.executemany('INSERT INTO tool_invocations (id, tool_call_id, agent_id, provider, model, selection_source, tool_name, status, duration_ms, task_excerpt, arguments_excerpt, judge_status, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)', rows)
                        for index in range(18):
                            db.execute("UPDATE tool_invocations SET judge_status='evaluated', relevance=?, arguments_alignment=?, usefulness=? WHERE id=?", (0.2 if index < 2 else 0.9, 0.2 if index < 1 else 0.9, 0.2 if index < 6 else 0.9, f'activity-{index}'))

                env.update(RUSHDINO_SERVER_URL=f'http://127.0.0.1:{backend_port}', RUSHDINO_WEB_PORT=str(web_port))
                frontend_port = free_port() if '--dev' in sys.argv else web_port
                env['RUSHDINO_WEB_VITE_PORT'] = str(frontend_port)
                entrypoint = 'scripts/dev.mjs' if '--dev' in sys.argv else 'server.mjs'
                gateway = subprocess.Popen(['bun', entrypoint], env=env, cwd=ROOT / 'web', stdout=gateway_log, stderr=subprocess.STDOUT)
                processes.append(gateway)
                ready(f'http://127.0.0.1:{frontend_port}/healthz', gateway)
                browser_host = 'localhost' if '--localhost' in sys.argv else '127.0.0.1'
                # The browser starts its session from a one-time launch link into the gateway (ADR 0063).
                request = urllib.request.Request(
                    f'http://127.0.0.1:{backend_port}/api/web/launch-tokens', data=b'{}', method='POST',
                    headers={'authorization': fixture.signature('POST', '/api/web/launch-tokens', b'{}'),
                             'content-type': 'application/json'})
                with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=10) as response:
                    token = json.load(response)['token']
                env['RUSHDINO_WEB_LAUNCH_URL'] = f'http://{browser_host}:{web_port}/?launch={token}'
                if '--inspect' in sys.argv:
                    print(f"Inspect URL: {env['RUSHDINO_WEB_LAUNCH_URL']}", flush=True)
                    time.sleep(600)
                    return
                browser_args = [
                    'bun',
                    'scripts/smoke-browser.mjs',
                    f'http://{browser_host}:{frontend_port}',
                    str(evidence),
                ]
                if '--model-choice' in sys.argv:
                    browser_args.append('--model-choice')
                if '--scroll' in sys.argv:
                    browser_args.append('--scroll')
                if '--tool-activity' in sys.argv:
                    browser_args.append('--tool-activity')
                if '--settings-layout' in sys.argv:
                    browser_args.append('--settings-layout')
                if '--context' in sys.argv:
                    browser_args.append('--context')
                if '--runtime-layout' in sys.argv:
                    browser_args.append('--runtime-layout')
                if '--questions' in sys.argv:
                    browser_args.append('--questions')
                if '--metrics' in sys.argv:
                    browser_args.append('--metrics')
                if '--skills' in sys.argv:
                    browser_args.append('--skills')
                if '--steering' in sys.argv:
                    browser_args.append('--steering')
                if '--updates' in sys.argv:
                    browser_args.append('--updates')
                result = subprocess.run(browser_args, cwd=ROOT / 'web', env=env)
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
