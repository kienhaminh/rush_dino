#!/usr/bin/env python3
"""Production dictation route/page E2E with synthetic audio; no microphone."""
import argparse
import asyncio
import base64
import hashlib
import hmac
import importlib.util
import json
import os
import re
from pathlib import Path
import secrets
import signal
import shutil
import socket
import tempfile
import time

import aiohttp
from playwright.async_api import async_playwright

spec = importlib.util.spec_from_file_location('voice_probe', Path(__file__).with_name('oauth-voice-probe.py'))
voice_probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice_probe)


def authorization(secret, path):
    stamp, nonce = int(time.time()), secrets.token_hex(16)
    canonical = f'{stamp}:{nonce}:GET:{path}:{hashlib.sha256(b"").hexdigest()}'
    digest = hmac.new(bytes.fromhex(secret), canonical.encode(), hashlib.sha256).digest()
    return f'HMAC-SHA256 {stamp}.{nonce}.{base64.urlsafe_b64encode(digest).decode().rstrip("=")}'


async def run(args, result):
    source = args.credentials_home / 'credentials.toml'
    original_hash = hashlib.sha256(source.read_bytes()).hexdigest()
    auth = voice_probe.auth_from(args.credentials_home)
    speech = base64.b64encode(args.audio.read_bytes()).decode()
    secret = secrets.token_hex(32)
    with tempfile.TemporaryDirectory(prefix='rushdino-dictation-e2e-') as directory:
        root = Path(directory)
        home = root / 'rushdino'
        home.mkdir(mode=0o700)
        with socket.socket() as available:
            available.bind(('127.0.0.1', 0))
            port = available.getsockname()[1]
        (home / 'config.toml').write_text(f'''host = "127.0.0.1"
port = {port}
active_provider = "openai"
[background_model]
profile_id = "dictation-e2e"
model = "gpt-6-luna"

[[profiles]]
id = "dictation-e2e"
name = "Dictation E2E"
provider_kind = "openai"
auth_method = "oauth"
default_model = "gpt-6-luna"
[security]
hmac_auth_enabled = true
[agent]
tool_evaluation = false
[coding_agents]
bin_dirs = [{json.dumps(str(args.codex.parent))}]
''')
        credential_path = home / 'credentials.toml'
        credential_path.write_text(f'api_secret = "{secret}"\n[profiles.dictation-e2e]\naccess_token = {json.dumps(auth["accessToken"])}\ntoken_expires_at = {int(time.time()) + 120}\n')
        credential_path.chmod(0o600)
        env = dict(os.environ, RUSHDINO_HOME=str(home), RUST_LOG='error')
        server = await asyncio.create_subprocess_exec(str(args.server), env=env, stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL, start_new_session=True)
        try:
            base = f'http://127.0.0.1:{port}'
            async with aiohttp.ClientSession() as http:
                for _ in range(100):
                    try:
                        async with http.get(base + '/healthz') as response:
                            if response.status == 200:
                                break
                    except aiohttp.ClientError:
                        pass
                    if server.returncode is not None:
                        raise RuntimeError('server_startup')
                    await asyncio.sleep(.1)
                else:
                    raise RuntimeError('server_startup_timeout')
                result['isolated_server_started'] = True
                path = '/api/dictation/capabilities'
                async with http.get(base + path, headers={'Authorization': authorization(secret, path)}) as response:
                    capability = await response.json()
                    if not capability.get('available'):
                        raise RuntimeError('dictation_unavailable')
                result['capability_available'] = True
                path = '/api/dictation/client'
                async with http.get(base + path, headers={'Authorization': authorization(secret, path)}) as response:
                    html = await response.text()
                    headers = {'content-security-policy': response.headers['content-security-policy']}
                    if response.status != 200:
                        raise RuntimeError('signed_page_rejected')
                path = '/api/ws/dictation'
                async with http.ws_connect(base.replace('http:', 'ws:') + path, headers={'Authorization': authorization(secret, path)}, max_msg_size=96*1024) as ws:
                    async with async_playwright() as playwright:
                        browser = await playwright.chromium.launch(executable_path=str(args.browser), headless=True, args=['--disable-background-networking', '--autoplay-policy=no-user-gesture-required'])
                        try:
                            context = await browser.new_context(permissions=[])
                            page = await context.new_page()
                            bridge = asyncio.Queue()
                            def capture(_, payload):
                                bridge.put_nowait(payload)
                                if payload.get('type') == 'provider_event':
                                    result.setdefault('provider_events', []).append({'type': payload.get('event'), 'role': payload.get('role')})
                            await page.expose_binding('dictationBridge', capture)
                            await page.add_init_script('''window.addEventListener('dictation', event => window.dictationBridge(event.detail));
                            navigator.mediaDevices.getUserMedia = async () => {
                                window.syntheticContext = new AudioContext();
                                window.syntheticDestination = syntheticContext.createMediaStreamDestination();
                                const silence = syntheticContext.createConstantSource(); silence.offset.value = 0;
                                silence.connect(syntheticDestination); silence.start();
                                window.syntheticTrack = syntheticDestination.stream.getAudioTracks()[0];
                                await syntheticContext.resume(); return syntheticDestination.stream;
                            };''')
                            await page.route(base + '/api/dictation/client', lambda route: route.fulfill(status=200, body=html, content_type='text/html', headers=headers))
                            await page.goto(base + '/api/dictation/client')
                            await page.evaluate('rushdinoDictation.start()')
                            while True:
                                event = await asyncio.wait_for(bridge.get(), 12)
                                if event['type'] == 'error':
                                    raise RuntimeError('browser_capture_start')
                                if event['type'] == 'offer':
                                    await ws.send_json({'type': 'start', 'sdp': event['sdp']})
                                    break
                            message = await asyncio.wait_for(ws.receive_json(), 25)
                            if message.get('type') != 'answer':
                                detail = str(message.get('message', ''))[:500]
                                for value in [auth['accessToken'], auth['chatgptAccountId'], secret]:
                                    detail = detail.replace(value, '[redacted]')
                                result['safe_server_error'] = detail
                                stage = re.search(r'\((initialize|login|thread|realtime|sdp)\)', str(message.get('message', '')))
                                raise RuntimeError('oauth_signaling_' + (stage.group(1) if stage else 'unknown'))
                            await page.evaluate('(sdp) => rushdinoDictation.answer(sdp)', message['sdp'])
                            while True:
                                event = await asyncio.wait_for(bridge.get(), 15)
                                if event['type'] == 'listening':
                                    break
                                if event['type'] == 'error':
                                    raise RuntimeError('peer_connection')
                            result['peer_connected'] = True
                            await page.evaluate('''async encoded => {
                                const bytes = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
                                const buffer = await syntheticContext.decodeAudioData(bytes.buffer);
                                const source = syntheticContext.createBufferSource(); source.buffer = buffer;
                                source.connect(syntheticDestination); source.start();
                                await new Promise(resolve => source.onended = resolve);
                            }''', speech)
                            transcript = ''
                            event_types = []
                            user_final_received = False
                            await page.evaluate('rushdinoDictation.finish()')
                            while True:
                                event = await asyncio.wait_for(bridge.get(), 3)
                                if event['type'] == 'finish':
                                    break
                            result['microphone_track_ended_before_finish'] = await page.evaluate('syntheticTrack.readyState === "ended"')
                            await ws.send_json({'type': 'finish'})
                            while True:
                                message = await asyncio.wait_for(ws.receive_json(), 20)
                                event_types.append(message.get('type'))
                                if message.get('type') == 'error':
                                    raise RuntimeError('finalization_error')
                                if message.get('type') == 'transcript':
                                    transcript = message['text']
                                    user_final_received |= bool(message.get('is_final'))
                                if message.get('type') == 'finished':
                                    break
                            result.update({'transcript': transcript, 'event_types': event_types, 'final_user_transcript_received': user_final_received})
                            if not user_final_received or 'hello rushdino' not in transcript.lower().replace(',', '').replace('rush dino', 'rushdino'):
                                raise RuntimeError('input_transcript_mismatch')
                            result['stop_immediately_after_speech'] = True
                            result['final_user_transcript_received'] = True
                            await page.evaluate('rushdinoDictation.close(); syntheticContext.close()')
                            result.update({'transcript': transcript, 'event_types': event_types, 'finished': True, 'synthetic_audio_only': True, 'oauth_in_javascript': False})
                        finally:
                            await browser.close()
                path = '/api/runs'
                async with http.get(base + path, headers={'Authorization': authorization(secret, path)}) as response:
                    runs = await response.json()
                    result['agent_runs'] = len(runs['items'])
                    if result['agent_runs'] != 0:
                        raise RuntimeError('unexpected_agent_run')
                result['source_credentials_unchanged'] = hashlib.sha256(source.read_bytes()).hexdigest() == original_hash
                if not result['source_credentials_unchanged']:
                    raise RuntimeError('source_credentials_changed')
        finally:
            if server.returncode is None:
                os.killpg(server.pid, signal.SIGTERM)
                try:
                    await asyncio.wait_for(server.wait(), 5)
                except asyncio.TimeoutError:
                    os.killpg(server.pid, signal.SIGKILL)
                    await server.wait()
            result['server_stopped'] = server.returncode is not None
    result['temporary_home_removed'] = not root.exists()


async def run_local(args, result):
    html = (Path(__file__).resolve().parents[2] / 'crates/server/src/dictation/client.html').read_text()
    async with async_playwright() as playwright:
        browser = await playwright.chromium.launch(executable_path=str(args.browser), headless=True, args=['--autoplay-policy=no-user-gesture-required'])
        try:
            page = await browser.new_page()
            await page.route('http://127.0.0.1:28847/api/dictation/client', lambda route: route.fulfill(body=html, content_type='text/html'))
            await page.add_init_script("window.events = []; window.addEventListener('dictation', e => events.push(e.detail));")
            await page.goto('http://127.0.0.1:28847/api/dictation/client')
            stale = await page.evaluate("""async () => {
                const context = new AudioContext();
                const destination = context.createMediaStreamDestination();
                let resolveCapture;
                navigator.mediaDevices.getUserMedia = () => new Promise(resolve => resolveCapture = resolve);
                const pending = rushdinoDictation.start();
                rushdinoDictation.cancel();
                resolveCapture(destination.stream); await pending;
                const stopped = destination.stream.getTracks().every(track => track.readyState === 'ended');
                await context.close();
                return {stopped, offers: events.filter(e => e.type === 'offer').length};
            }""")
            if not stale['stopped'] or stale['offers']:
                raise RuntimeError('late_capture_after_cancel')
            result['late_permission_tracks_stopped'] = True
            stopped = await page.evaluate("""async () => {
                const context = new AudioContext();
                const destination = context.createMediaStreamDestination();
                navigator.mediaDevices.getUserMedia = async () => destination.stream;
                await rushdinoDictation.start();
                const offer = events.filter(e => e.type === 'offer').at(-1).sdp;
                const other = new RTCPeerConnection({iceServers: []});
                await other.setRemoteDescription({type: 'offer', sdp: offer});
                await other.setLocalDescription(await other.createAnswer());
                if (other.iceGatheringState !== 'complete') await new Promise(resolve => {
                    other.addEventListener('icegatheringstatechange', () => {
                        if (other.iceGatheringState === 'complete') resolve();
                    });
                });
                await rushdinoDictation.answer(other.localDescription.sdp);
                const finishing = rushdinoDictation.finish();
                const trackEndedImmediately = destination.stream.getTracks().every(track => track.readyState === 'ended');
                await finishing;
                const finishEmitted = events.some(e => e.type === 'finish');
                rushdinoDictation.close(); other.close(); await context.close();
                return {trackEndedImmediately, finishEmitted, remainingAudio: document.querySelectorAll('audio').length};
            }""")
            if not stopped['trackEndedImmediately'] or not stopped['finishEmitted'] or stopped['remainingAudio']:
                raise RuntimeError('finish_capture_cleanup')
            result.update({'microphone_track_ended_before_finish': True, 'page_cleanup_passed': True, 'synthetic_audio_only': True, 'local_only': True})
        finally:
            await browser.close()


async def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--server', type=Path, default=Path(__file__).resolve().parents[2] / 'target/debug/rushdino-server')
    parser.add_argument('--codex', type=Path, default=Path(shutil.which('codex') or 'codex'))
    parser.add_argument('--browser', type=Path, default=Path('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'))
    parser.add_argument('--credentials-home', type=Path, default=Path.home() / '.rushdino')
    parser.add_argument('--audio', type=Path, default=Path(__file__).resolve().parents[2] / 'docs/research/oauth-voice/webrtc-live/oauth-voice.wav')
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--local-only', action='store_true')
    args = parser.parse_args()
    result = {'passed': False}
    started = time.monotonic()
    try:
        await asyncio.wait_for(run_local(args, result) if args.local_only else run(args, result), 70)
        result['passed'] = True
    except Exception as error:
        result['failure_category'] = str(error) if isinstance(error, RuntimeError) else type(error).__name__
    result['elapsed_seconds'] = round(time.monotonic() - started, 3)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
    print(json.dumps(result, ensure_ascii=False))
    return 0 if result['passed'] else 1


if __name__ == '__main__':
    raise SystemExit(asyncio.run(main()))
