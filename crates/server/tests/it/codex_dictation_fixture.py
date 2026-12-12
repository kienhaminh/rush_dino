#!/Library/Developer/CommandLineTools/usr/bin/python3
import json
import os
from pathlib import Path
import subprocess
import sys
import threading

MODE = '__MODE__'
THREAD = 'dictation-fixture'


def send(value):
    print(json.dumps(value), flush=True)


def event(method, **params):
    send({'method': method, 'params': dict(threadId=THREAD, **params)})


child = None
final_sent = threading.Event()

# Leave time for the client to request finish while the draft is still partial.
FINAL_DELAY = 0.75

def delayed_final():
    final_sent.set()
    event("thread/realtime/transcript/done", role="user", text="Gửi bản nháp.")

for line in sys.stdin:
    request = json.loads(line)
    method = request.get('method')
    params = request.get('params', {})
    result = {}
    if method == 'account/login/start':
        assert params['type'] == 'chatgptAuthTokens'
        assert params['chatgptAccountId'] == 'dictation-test-account'
        assert params['accessToken'] not in ' '.join(sys.argv)
        assert params['accessToken'] not in str(dict(os.environ))
        if MODE == 'auth_error':
            send({'id': request['id'], 'error': {'code': 401, 'message': params['accessToken']}})
            continue
    elif method == 'thread/start':
        try:
            Path(__file__).parents[3].joinpath('auth.json').read_text()
            raise AssertionError('Codex sibling credentials became readable')
        except PermissionError:
            pass
        assert params['ephemeral'] is True
        assert params['sandbox'] == 'read-only'
        assert params['approvalPolicy'] == 'never'
        assert Path(os.environ['HOME']).parent == Path(os.environ['CODEX_HOME']).parent
        assert Path(params['cwd']) == Path(os.environ['HOME']).parent
        assert params['runtimeWorkspaceRoots'] == [str(Path(os.environ['HOME']).parent)]
        config = (Path(os.environ['CODEX_HOME']) / 'config.toml').read_text()
        assert 'cli_auth_credentials_store = "ephemeral"' in config
        assert 'shell_tool = false' in config and 'plugins = false' in config
        assert 'image_generation = false' in config and 'multi_agent = false' in config
        result = {'thread': {'id': THREAD}}
    elif method == 'thread/realtime/start':
        assert params['transport']['type'] == 'webrtc'
        assert params['version'] == 'v3'
        assert params['outputModality'] == 'audio'
        assert params['includeStartupContext'] is False
        assert params['clientManagedHandoffs'] is True
        assert params['flushTranscriptTailOnSessionEnd'] is False
        if MODE == 'hang':
            child = subprocess.Popen(['/bin/sleep', '300'])
            continue
    elif method == 'thread/realtime/stop':
        if MODE in ['delayed_final', 'earlier_final']:
            assert final_sent.is_set(), 'Stopped before the delayed final transcript'
        elif MODE != 'missing_final':
            event('thread/realtime/transcript/done', role='user', text='Gửi bản nháp.')
    elif method == 'turn/start':
        raise RuntimeError('Dictation must never start an agent turn')
    if 'id' in request:
        send({'id': request['id'], 'result': result})
    if method == 'thread/realtime/start':
        event('thread/realtime/sdp', sdp='v=0\r\nfixture-answer')
        if MODE == 'disconnect':
            child = subprocess.Popen(['/bin/sleep', '300'])
            event('thread/realtime/transcript/done', role='user', text=str(child.pid))
        elif MODE == 'unexpected_request':
            send({'id': 900, 'method': 'item/commandExecution/requestApproval', 'params': {}})
        elif MODE == 'runtime_error':
            event('thread/realtime/error', message='backend internal failure')
        elif MODE == 'earlier_final':
            event('thread/realtime/transcript/delta', role='user', delta='Xin ')
            def earlier_final():
                event('thread/realtime/transcript/done', role='user', text='Xin chào.')
                event('thread/realtime/transcript/delta', role='user', delta='Gửi ')
                threading.Timer(FINAL_DELAY - 0.25, delayed_final).start()
            threading.Timer(0.25, earlier_final).start()
        elif MODE == 'oversized':
            event('thread/realtime/transcript/delta', role='user', delta='x'*600000)
        else:
            event('thread/realtime/transcript/delta', role='assistant', delta='DO NOT COPY ASSISTANT')
            event('thread/realtime/transcript/done', role='assistant', text='DO NOT COPY ASSISTANT')
            event('thread/realtime/transcript/delta', role='user', delta='Xin ')
            event('thread/realtime/transcript/delta', role='user', delta='chào.')
            event('thread/realtime/transcript/done', role='user', text='Xin chào.')
            event('thread/realtime/transcript/delta', role='user', delta='Gửi ')
            event('thread/realtime/transcript/delta', role='user', delta='bản nháp.')

            if MODE == 'delayed_final':
                threading.Timer(FINAL_DELAY, delayed_final).start()
