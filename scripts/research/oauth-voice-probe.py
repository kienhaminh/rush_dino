#!/usr/bin/env python3
"""Bounded Codex OAuth voice feasibility probe; see docs/research/oauth-voice."""
import argparse
import asyncio
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import tempfile
import time
import tomllib
import wave


class Client:
    def __init__(self, child):
        self.child = child
        self.sequence = 0
        self.events = []
        self.secret_values = []

    def clean(self, value):
        text = str(value)
        for secret in self.secret_values:
            if secret:
                text = text.replace(secret, '[redacted]')
        return text[:1500]

    async def read(self, timeout=15):
        line = await asyncio.wait_for(self.child.stdout.readline(), timeout)
        if not line:
            raise RuntimeError('app-server output closed')
        message = json.loads(line)
        if 'method' in message and 'id' in message:
            await self.send({'id': message['id'], 'error': {'code': -32600, 'message': 'Research probe declines tools, approvals and credential refresh'}})
            raise RuntimeError('Unexpected server request: ' + message['method'])
        if 'method' in message:
            self.events.append(message)
            if message['method'] == 'thread/realtime/error':
                raise RuntimeError(self.clean(message.get('params', {}).get('message', 'realtime error')))
        return message

    async def send(self, message):
        self.child.stdin.write((json.dumps(message) + '\n').encode())
        await self.child.stdin.drain()

    async def request(self, method, params):
        self.sequence += 1
        request_id = self.sequence
        await self.send({'id': request_id, 'method': method, 'params': params})
        while True:
            message = await self.read()
            if message.get('id') == request_id:
                if 'error' in message:
                    raise RuntimeError(self.clean(message['error'].get('message', 'RPC error')))
                return message.get('result', {})


def auth_from(home):
    config = tomllib.loads((home / 'config.toml').read_text())
    credentials = tomllib.loads((home / 'credentials.toml').read_text())
    profiles = [profile for profile in config.get('profiles', []) if profile.get('provider_kind') == 'openai' and profile.get('auth_method') == 'oauth' and credentials.get('profiles', {}).get(profile['id'], {}).get('access_token')]
    profiles.sort(key=lambda profile: (profile['id'] != config.get('default_profile_id'), profile['id']))
    if not profiles:
        raise RuntimeError('No connected RushDino OpenAI OAuth profile')
    secret = credentials['profiles'][profiles[0]['id']]
    expiry = secret.get('token_expires_at')
    if expiry is not None and expiry <= time.time():
        raise RuntimeError('Saved OAuth expired; probe does not refresh credentials')
    token = secret['access_token'].strip()
    claims = json.loads(base64.urlsafe_b64decode(token.split('.')[1] + '==='))
    account = claims['https://api.openai.com/auth']
    return {'type': 'chatgptAuthTokens', 'accessToken': token, 'chatgptAccountId': account['chatgpt_account_id'], 'chatgptPlanType': account.get('chatgpt_plan_type')}


async def probe(args, result):
    binary = shutil.which('codex')
    if not binary:
        raise RuntimeError('Codex CLI not installed')
    with tempfile.TemporaryDirectory(prefix='rushdino-oauth-voice-') as directory:
        root = Path(directory)
        home, codex_home, tmp = [root / name for name in ['home', 'codex-home', 'tmp']]
        for path in [home, codex_home, tmp]:
            path.mkdir()
        (codex_home / 'config.toml').write_text('cli_auth_credentials_store = "ephemeral"\nweb_search = "disabled"\n[features]\nrealtime_conversation = true\nshell_tool = false\nunified_exec = false\napps = false\nplugins = false\nmulti_agent = false\nimage_generation = false\nview_image = false\ncomputer_use = false\nbrowser_use = false\nin_app_browser = false\n')
        environment = {'PATH': str(Path(binary).parent) + ':/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(codex_home), 'TMPDIR': str(tmp), 'LANG': 'en_US.UTF-8', 'SSL_CERT_FILE': '/private/etc/ssl/cert.pem'}
        child = await asyncio.create_subprocess_exec(binary, 'app-server', '--stdio', cwd=root, env=environment, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL, limit=2*1024*1024, start_new_session=True)
        client = Client(child)
        try:
            await client.request('initialize', {'clientInfo': {'name': 'rushdino-voice-research', 'version': '0.1'}, 'capabilities': {'experimentalApi': True}})
            await client.send({'method': 'initialized', 'params': {}})
            voices = await client.request('thread/realtime/listVoices', {})
            result['voice_catalog'] = voices
            result['local_protocol_supported'] = True
            if not args.live:
                return
            auth = auth_from(args.credentials_home)
            client.secret_values = [auth['accessToken'], auth['chatgptAccountId']]
            await client.request('account/login/start', auth)
            result['external_oauth_login_accepted'] = True
            thread = await client.request('thread/start', {'cwd': str(root), 'ephemeral': True, 'sandbox': 'read-only', 'approvalPolicy': 'never', 'baseInstructions': 'This is a synthetic voice connectivity probe. Never delegate, execute tools, read files or perform tasks.', 'runtimeWorkspaceRoots': [str(root)], 'environments': [], 'config': {'web_search': 'disabled'}})
            thread_id = thread['thread']['id']
            started_at = time.monotonic()
            await client.request('thread/realtime/start', {'threadId': thread_id, 'outputModality': 'audio', 'version': args.version, 'transport': {'type': 'websocket'}, 'includeStartupContext': False, 'clientManagedHandoffs': True, 'prompt': 'You are testing a voice connection. When asked, speak only the exact requested short phrase. Do not delegate tasks or call tools.'})
            await client.request('thread/realtime/appendText', {'threadId': thread_id, 'text': 'Say exactly: Hello RushDino.', 'role': 'user'})
            chunks = []
            transcripts = []
            event_index = 0
            while time.monotonic() - started_at < 25:
                for message in client.events[event_index:]:
                    method = message['method']
                    params = message.get('params', {})
                    if method == 'thread/realtime/outputAudio/delta':
                        chunks.append(params['audio'])
                        result.setdefault('first_audio_seconds', round(time.monotonic() - started_at, 3))
                    elif method in ['thread/realtime/transcript/delta', 'thread/realtime/item/transcript/delta']:
                        transcripts.append(params.get('delta', ''))
                    elif method == 'thread/realtime/closed':
                        raise RuntimeError('Realtime session closed before probe finished: ' + str(params.get('reason')))
                event_index = len(client.events)
                try:
                    await client.read(timeout=1.5 if chunks else 8)
                except asyncio.TimeoutError:
                    if chunks:
                        break
            if not chunks:
                raise RuntimeError('No output audio received; startup acceptance alone does not prove voice access')
            rate, channels = chunks[0]['sampleRate'], chunks[0]['numChannels']
            assert rate > 0 and channels > 0
            assert all(chunk['sampleRate'] == rate and chunk['numChannels'] == channels for chunk in chunks)
            audio = b''.join(base64.b64decode(chunk['data'], validate=True) for chunk in chunks)
            assert 0 < len(audio) <= 4*1024*1024 and len(audio) % (channels * 2) == 0
            declared = [chunk for chunk in chunks if chunk.get('samplesPerChannel') is not None]
            assert all(len(base64.b64decode(chunk['data'])) == chunk['samplesPerChannel'] * channels * 2 for chunk in declared)
            args.out.mkdir(parents=True, exist_ok=True)
            output = args.out / 'oauth-voice.wav'
            with wave.open(str(output), 'wb') as wav:
                wav.setnchannels(channels)
                wav.setsampwidth(2)
                wav.setframerate(rate)
                wav.writeframes(audio)
            result.update({'audio_received': True, 'audio_bytes': len(audio), 'sample_rate': rate, 'channels': channels, 'duration_seconds': round(len(audio) / (rate * channels * 2), 3), 'audio_sha256': hashlib.sha256(audio).hexdigest(), 'wav_pcm16le_assumption': True, 'transcript': client.clean(''.join(transcripts)), 'audio_file': output.name})
            await client.request('thread/realtime/stop', {'threadId': thread_id})
            result['stop_accepted'] = True
        finally:
            result['event_methods'] = sorted({event['method'] for event in client.events})
            child.stdin.close()
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                await asyncio.wait_for(child.wait(), 3)
            except asyncio.TimeoutError:
                os.killpg(child.pid, signal.SIGKILL)
                await child.wait()
            result['process_stopped'] = child.returncode is not None
        result['ephemeral_auth_file_absent'] = not (codex_home / 'auth.json').exists()


async def main(args):
    result = {'live': args.live, 'version': args.version, 'microphone_used': False, 'api_key_used': False, 'status': 'failed'}
    try:
        await asyncio.wait_for(probe(args, result), 50)
        result['status'] = 'passed'
    except Exception as error:
        result['error'] = str(error)[:1500]
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
    return 0 if result['status'] == 'passed' else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--live', action='store_true', help='Use existing RushDino OAuth; consumes account quota')
    parser.add_argument('--version', choices=['v1', 'v2', 'v3'], default='v3')
    parser.add_argument('--credentials-home', type=Path, default=Path.home() / '.rushdino')
    parser.add_argument('--out', type=Path, required=True)
    raise SystemExit(asyncio.run(main(parser.parse_args())))
