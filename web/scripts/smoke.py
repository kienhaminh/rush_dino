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
        if path == '/__test/task-planner-started':
            body = json.dumps({'started': self.server.task_planner_started.is_set()}).encode()
            return self._reply(200, body, 'application/json')
        if path == '/__test/release-task-planner':
            self.server.task_planner_release.set()
            return self._reply(200, b'{"released":true}', 'application/json')
        if path == '/__test/script-workflow-planner-called':
            request = self.server.script_workflow_planner_request or {}
            task = request.get('task', {})
            body = json.dumps(
                {
                    'called': self.server.script_workflow_planner_called.is_set(),
                    'workflowSelection': task.get('workflowSelection'),
                    'preferredProcessId': task.get('preferredProcessId'),
                    'availableProcessModes': [
                        process.get('mode') for process in request.get('processes', [])
                    ],
                }
            ).encode()
            return self._reply(200, body, 'application/json')
        return super().do_GET()

    def do_POST(self):
        if self.path.split('?')[0] != '/v1/chat/completions':
            return self._unhandled()
        payload = json.loads(self._body())
        messages = payload.get('messages', [])
        last_user = max((i for i, m in enumerate(messages) if m.get('role') == 'user'), default=-1)
        content = str(messages[last_user].get('content', '')) if last_user >= 0 else ''
        answered = any(m.get('role') == 'tool' for m in messages[last_user + 1:])
        system = str(messages[0].get('content', '')) if messages else ''
        try:
            value = json.loads(content)
        except (json.JSONDecodeError, TypeError):
            value = None
        if 'web-smoke-scroll' in content:
            time.sleep(1)
        if 'web-smoke-cancel' in content:
            time.sleep(10)
        if 'SCRIPT_WORKFLOW_PLANNER' in system and value:
            task = value.get('task', {})
            criteria = task.get('criteria', [])
            self.server.script_workflow_planner_request = value
            self.server.script_workflow_planner_called.set()
            node_id = 'adaptive_result'
            validator_source = ' '.join(
                [
                    "const nodeId = 'adaptive_result';",
                    "const output = input.inputs.outputs?.[nodeId] ?? '';",
                    'const criterionResults = input.criteria.map(criterion => {',
                    "const passed = typeof output === 'string' && output.includes(criterion);",
                    'return {criterion, passed, evidence: passed ? [{nodeId, quote: criterion}] : []};',
                    '});',
                    'const passed = criterionResults.length > 0 && criterionResults.every(item => item.passed);',
                    "return {passed, summary: passed ? 'Adaptive PM script batch passed every Task criterion.' : 'Adaptive PM script batch is missing criterion evidence.', criteria: criterionResults};",
                ]
            )
            graph = {
                'schemaVersion': 4,
                'objective': 'Produce a deterministic result for every adaptive Task criterion.',
                'criteria': criteria,
                'maxConcurrency': 1,
                'nodes': [
                    {
                        'id': node_id,
                        'capability': 'script',
                        'instructions': 'Return the smoke evidence token and preserve every Task criterion.',
                        'dependsOn': [],
                        'inputs': [],
                        'outputs': [],
                        'arguments': {},
                        'inputSchema': {
                            'type': 'object',
                            'properties': {},
                            'required': [],
                            'additionalProperties': False,
                        },
                        'outputSchema': {
                            'type': 'object',
                            'properties': {
                                'result': {'type': 'string'},
                                'criteria': {'type': 'array', 'items': {'type': 'string'}},
                            },
                            'required': ['result', 'criteria'],
                            'additionalProperties': False,
                        },
                        'script': {
                            'source': "const criteria = rd.context.workflow.task.criteria; return {result: 'adaptive-smoke-evidence-174 ' + criteria.join(' | '), criteria};",
                        },
                        'validator': {'source': validator_source, 'criteria': criteria},
                        'timeoutSeconds': 60,
                        'maxAttempts': 1,
                    }
                ],
                'edges': [],
                'validator': {'source': validator_source, 'criteria': criteria},
            }
            response = {
                'reason': (
                    'No approved adaptive Workflow is available, so this Task '
                    'needs an ad hoc script batch.'
                ),
                'graph': graph,
            }
            delta = {'content': json.dumps(response)}
            chunk = {
                'choices': [
                    {'index': 0, 'delta': delta, 'finish_reason': 'stop'}
                ],
                'usage': {
                    'prompt_tokens': 40,
                    'completion_tokens': 5,
                    'total_tokens': 45,
                },
            }
            body = ('data: %s\n\ndata: [DONE]\n\n' % json.dumps(chunk)).encode()
            try:
                self._reply(200, body, 'text/event-stream')
            except (BrokenPipeError, ConnectionResetError):
                pass
            return
        if 'TASK_PROCESS_ROUTER' in system and value:
            task = value.get('task', {})
            phases = value.get('phases', [])
            title = task.get('title')
            agents = value.get('agents', [])
            agent_id = next(
                (
                    agent if isinstance(agent, str) else agent.get('id') or agent.get('agentId')
                    for agent in agents
                    if (isinstance(agent, str) and agent)
                    or (isinstance(agent, dict) and (agent.get('id') or agent.get('agentId')))
                ),
                None,
            )
            if title == 'Browser task cancellation' and not phases:
                self.server.task_planner_started.set()
                self.server.task_planner_release.wait(25)
            if phases:
                response = {
                    'decision': 'complete',
                    'summary': 'web-smoke-task-completed-result',
                    'criteriaEvidence': [
                        {
                            'criterion': task['criteria'][0],
                            'phaseOrdinal': 0,
                            'nodeId': 'generated_result',
                            'quote': 'web-smoke-task-generated-node-output',
                        },
                    ],
                }
            else:
                node = {
                    'id': 'generated_result',
                    'capability': 'agent',
                    'instructions': 'Produce web-smoke-task-generated-node-output as the result.',
                    'dependsOn': [],
                    'inputs': [],
                    'outputs': [],
                    'timeoutSeconds': 60,
                    'maxAttempts': 1,
                }
                if agent_id:
                    node['agentId'] = agent_id
                response = {
                    'decision': 'continue',
                    'processId': task.get('preferredProcessId') or 'analysis',
                    'graph': {
                        'schemaVersion': 2,
                        'objective': 'Create the requested browser smoke result',
                        'criteria': ['The generated browser result is available.'],
                        'maxConcurrency': 1,
                        'nodes': [node],
                    },
                }
            delta = {'content': json.dumps(response)}
            finish = 'stop'
            chunk = {'choices': [{'index': 0, 'delta': delta, 'finish_reason': finish}], 'usage': {'prompt_tokens': 40, 'completion_tokens': 5, 'total_tokens': 45}}
            body = ('data: %s\n\ndata: [DONE]\n\n' % json.dumps(chunk)).encode()
            try:
                self._reply(200, body, 'text/event-stream')
            except (BrokenPipeError, ConnectionResetError):
                pass
            return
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
        elif 'web-smoke-workflow-legacy' in content and not answered:
            project_tool = {
                'name': 'workflow',
                'arguments': {
                    'action': 'create',
                    'graph': {
                        'schemaVersion': 2,
                        'objective': 'Browser smoke legacy graph',
                        'criteria': ['Legacy graph fixture renders'],
                        'maxConcurrency': 1,
                        'nodes': [
                            {
                                'id': 'legacy_step',
                                'capability': 'agent',
                                'instructions': 'Legacy graph fixture node.',
                                'dependsOn': [],
                                'inputs': [],
                                'outputs': [],
                                'timeoutSeconds': 60,
                                'maxAttempts': 1,
                            },
                        ],
                    },
                },
            }
        elif 'web-smoke-workflow-create' in content and not answered:
            project_id = next(
                (word for word in content.split() if word.startswith('proj_')),
                None,
            )
            if not project_id:
                raise ValueError('Workflow smoke prompt did not include its Project id')
            project_tool = {
                'name': 'workflow',
                'arguments': {
                    'action': 'create',
                    'projectId': project_id,
                    'graph': {
                        'schemaVersion': 3,
                        'objective': 'Browser smoke dependency workflow',
                        'criteria': ['Browser smoke workflow output is available'],
                        'maxConcurrency': 1,
                        'input': {},
                        'inputSchema': {'type': 'object'},
                        'nodes': [
                            {
                                'id': 'prepare_output',
                                'capability': 'agent',
                                'instructions': 'Produce the browser smoke workflow output.',
                                'dependsOn': [],
                                'inputs': [],
                                'outputs': [],
                                'inputSchema': {'type': 'object'},
                                'outputSchema': {'type': 'string', 'minLength': 1},
                                'timeoutSeconds': 60,
                                'maxAttempts': 1,
                            },
                            {
                                'id': 'verify_output',
                                'capability': 'agent',
                                'instructions': 'Verify the prepared browser smoke output.',
                                'dependsOn': ['prepare_output'],
                                'inputs': [],
                                'outputs': [],
                                'inputSchema': {'type': 'object'},
                                'outputSchema': {'type': 'string', 'minLength': 1},
                                'timeoutSeconds': 60,
                                'maxAttempts': 1,
                            },
                        ],
                        'edges': [
                            {'from': 'prepare_output', 'to': 'verify_output', 'mappings': []},
                        ],
                    },
                },
            }
        elif 'web-smoke-workflow-link' in content and not answered:
            workflow_id = next(
                (word for word in content.split() if word.startswith('work_')),
                None,
            )
            if not workflow_id:
                raise ValueError('Workflow link smoke prompt did not include its Workflow id')
            workflow_link = f'[Open workflow](rushdino://workflows/{workflow_id})'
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
            delta = {'tool_calls': [{'index': 0, 'id': 'smoke-question-tool', 'type': 'function', 'function': {'name': 'request_user_input', 'arguments': json.dumps({
                'kind': 'form', 'version': 1, 'title': 'Which smoke option?', 'columns': 2,
                'sections': [{'id': 'routing', 'title': 'Scope', 'description': 'Choose how to prepare documentation.'}, {'id': 'output', 'title': 'Output'}],
                'fields': [
                    {'name': 'answer', 'section': 'routing', 'label': 'Answer', 'type': 'select', 'required': True, 'choices': [{'label': 'Create documentation in the project workspace and report its location', 'value': 'workspace'}, {'label': 'Review the existing documentation first', 'value': 'review'}]},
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
        elif 'web-smoke-studio-action' in content and not answered:
            delta = {'tool_calls': [{'index': 0, 'id': 'smoke-studio-action', 'type': 'function', 'function': {'name': 'studio_action', 'arguments': json.dumps({
                'action': 'call', 'name': 'addNote', 'input': {'text': 'from the smoke agent'}
            })}}]}
            finish = 'tool_calls'
        elif 'web-smoke-selected-skill' in content:
            context = json.dumps(messages, ensure_ascii=False)
            version = 'v2' if 'skill-evidence-version-two-931' in context else 'v1' if 'skill-evidence-version-one-824' in context else 'missing'
            delta = {'content': 'Selected skill context: ' + version}
            finish = 'stop'
        elif 'web-smoke-workflow-link' in content:
            delta = {'content': workflow_link}
            finish = 'stop'
        elif 'Evaluate every success criterion' in content:
            request = json.loads(content)
            outputs = request['inputs']['outputs']
            node_id, output = next(iter(outputs.items()))
            delta = {'content': json.dumps({
                'passed': True,
                'criteria': [
                    {
                        'criterion': criterion,
                        'passed': True,
                        'evidence': [{'nodeId': node_id, 'quote': str(output)}],
                    }
                    for criterion in request['criteria']
                ],
                'summary': 'Browser smoke output verified.',
            })}
            finish = 'stop'
        elif 'web-smoke-task-generated-node-output' in json.dumps(messages, ensure_ascii=False):
            delta = {'content': json.dumps('web-smoke-task-generated-node-output')}
            finish = 'stop'
        elif 'isolated workflow node' in system:
            delta = {'content': json.dumps('web-smoke-workflow-node-output')}
            finish = 'stop'
        else:
            delta = {'content': ('Smoke answer received. ' + json.dumps([m.get('content') for m in messages[last_user + 1:] if m.get('role') == 'tool'], ensure_ascii=False)) if answered else 'Local web smoke reply.'}
            finish = 'stop'
        chunk = {'choices': [{'index': 0, 'delta': delta, 'finish_reason': finish}], 'usage': {'prompt_tokens': 40, 'completion_tokens': 5, 'total_tokens': 45}}
        if 'web-smoke-context-unscaled' in content:
            chunk.pop('usage', None)
        if 'web-smoke-context-reported' in content:
            usage = chunk.pop('usage')
            body = ('data: %s\n\ndata: %s\n\ndata: [DONE]\n\n' % (
                json.dumps(chunk), json.dumps({'choices': [], 'usage': usage})
            )).encode()
        else:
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
    # Supervisor control sockets must fit macOS's short Unix socket path limit.
    temporary_root = '/private/tmp' if sys.platform == 'darwin' and '--script-workflows' in sys.argv else None
    with tempfile.TemporaryDirectory(prefix='rushdino-web-smoke-', dir=temporary_root) as temporary:
        parent = Path(temporary)
        upstream = fixture.MockUpstream(evidence / 'llm.log')
        upstream.RequestHandlerClass = BrowserLlm
        upstream.task_planner_started = threading.Event()
        upstream.task_planner_release = threading.Event()
        upstream.script_workflow_planner_called = threading.Event()
        upstream.script_workflow_planner_request = None
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        backend_port, web_port = free_port(), free_port()
        home = fixture.make_home(parent, backend_port, upstream.base_url)
        if '--script-workflows' in sys.argv:
            supervisor = ROOT / 'target/debug/rushdino-supervisor'
            if not supervisor.is_file():
                raise RuntimeError(
                    'Build and sign target/debug/rushdino-supervisor before running --script-workflows'
                )
            with (home / 'config.toml').open('a') as config:
                config.write(
                    '\n[commands.process]\n'
                    'enabled = true\n'
                    f'supervisor_path = {json.dumps(str(supervisor))}\n'
                )
        if '--model-choice' in sys.argv or '--context' in sys.argv:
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
                if '--tasks' in sys.argv or '--script-workflows' in sys.argv:
                    env['RUSHDINO_WEB_SMOKE_UPSTREAM'] = upstream.base_url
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
                    'scripts/smoke-script-workflows.mjs' if '--script-workflows' in sys.argv else 'scripts/smoke-tasks.mjs' if '--tasks' in sys.argv else 'scripts/smoke-workflows.mjs' if '--workflows' in sys.argv else 'scripts/smoke-browser.mjs',
                    f'http://{browser_host}:{frontend_port}',
                    str(evidence),
                ]
                if '--model-choice' in sys.argv:
                    browser_args.append('--model-choice')
                if '--project-files' in sys.argv:
                    browser_args.append('--project-files')
                if '--project-documents' in sys.argv:
                    browser_args.append('--project-documents')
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
                if '--studios' in sys.argv:
                    browser_args.append('--studios')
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
