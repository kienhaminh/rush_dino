#!/usr/bin/env python3
"""No-microphone WebRTC probe using only existing RushDino OAuth."""
import argparse
import asyncio
import base64
import hashlib
import importlib.util
import json
import os
import re
from pathlib import Path
import shutil
import signal
import tempfile
import time

from playwright.async_api import async_playwright

spec = importlib.util.spec_from_file_location('voice_probe', Path(__file__).with_name('oauth-voice-probe.py'))
voice_probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice_probe)

OFFER = """async () => {
    window.pc = new RTCPeerConnection({iceServers: []});
    window.audioContext = new AudioContext();
    const destination = audioContext.createMediaStreamDestination();
    const silence = audioContext.createConstantSource();
    silence.offset.value = 0;
    silence.connect(destination);
    silence.start();
    window.localTrack = destination.stream.getAudioTracks()[0];
    pc.addTrack(localTrack, destination.stream);
    window.channel = pc.createDataChannel('oai-events');
    window.events = [];
    window.transcripts = [];
    channel.onmessage = ({data}) => {
        try {
            const event = JSON.parse(data);
            events.push(event.type || 'unknown');
            if (event.type?.includes('transcript') && typeof event.delta === 'string')
                transcripts.push(event.delta);
            if (event.type === 'error') window.peerError = event.error?.message || 'data channel error';
        } catch (_) { events.push('non-json'); }
    };
    window.recorded = [];
    window.decodedSamples = 0;
    window.decodedEnergy = 0;
    window.decodedPeak = 0;
    pc.ontrack = ({track}) => {
        const source = audioContext.createMediaStreamSource(new MediaStream([track]));
        const processor = audioContext.createScriptProcessor(2048, 2, 1);
        processor.onaudioprocess = ({inputBuffer}) => {
            for (let channel = 0; channel < inputBuffer.numberOfChannels; channel++) {
                const samples = inputBuffer.getChannelData(channel);
                for (const value of samples) {
                    decodedPeak = Math.max(decodedPeak, Math.abs(value));
                    decodedEnergy += value * value;
                }
                decodedSamples += samples.length;
            }
        };
        const mute = audioContext.createGain(); mute.gain.value = 0;
        source.connect(processor); processor.connect(mute); mute.connect(audioContext.destination);
        window.remoteTrack = track;
        window.playout = document.createElement('audio');
        playout.muted = true; playout.autoplay = true;
        playout.srcObject = new MediaStream([track]); document.body.appendChild(playout);
        playout.play().catch(error => { window.peerError = 'Muted playout: ' + error.message; });
        window.recorder = new MediaRecorder(new MediaStream([track]), {mimeType: 'audio/webm;codecs=opus'});
        recorder.onerror = e => { window.recordingError = e.error?.message || 'recorder error'; };
        recorder.ondataavailable = ({data}) => { if (data.size) recorded.push(data); };
        recorder.start(250);
    };
    await audioContext.resume();
    await pc.setLocalDescription(await pc.createOffer());
    if (pc.iceGatheringState !== 'complete') await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error('ICE gathering timeout')), 8000);
        pc.addEventListener('icegatheringstatechange', () => {
            if (pc.iceGatheringState === 'complete') { clearTimeout(timer); resolve(); }
        });
    });
    return pc.localDescription.sdp;
}"""

STATS = """async () => {
    const stats = await pc.getStats();
    const inbound = [...stats.values()].filter(s => s.type === 'inbound-rtp' && s.kind === 'audio');
    return {connection_state: pc.connectionState, ice_state: pc.iceConnectionState,
        data_channel_state: channel.readyState, data_event_types: [...new Set(events)],
        inbound: inbound.map(s => Object.fromEntries(Object.entries(s).filter(([k,v]) => typeof v === 'number' && k !== 'timestamp'))),
        codecs: [...stats.values()].filter(s => s.type === 'codec').map(s => ({mime_type: s.mimeType, payload_type: s.payloadType, clock_rate: s.clockRate, channels: s.channels})),
        track_muted: window.remoteTrack?.muted, track_state: window.remoteTrack?.readyState,
        recorder_state: window.recorder?.state, recording_error: window.recordingError || null,
        audio_context_state: audioContext.state, playout_paused: window.playout?.paused,
        audio_bytes_received: inbound.reduce((n,s) => n + (s.bytesReceived || 0), 0),
        audio_energy: inbound.reduce((n,s) => n + (s.totalAudioEnergy || 0), 0),
        audio_samples_received: inbound.reduce((n,s) => n + (s.totalSamplesReceived || 0), 0),
        decoded_samples: decodedSamples, decoded_peak: decodedPeak,
        decoded_mean_square: decodedSamples ? decodedEnergy / decodedSamples : 0,
        transcript: transcripts.join(''), peer_error: window.peerError || null};
}"""

RECORDING = """async () => {
    if (!window.recorder) return null;
    if (recorder.state !== 'inactive') await new Promise(resolve => {
        recorder.addEventListener('stop', resolve, {once: true}); recorder.stop();
    });
    const blob = new Blob(recorded, {type: 'audio/webm;codecs=opus'});
    if (blob.size > 4*1024*1024) throw new Error('Recording too large');
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let binary = ''; for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary);
}"""


async def run(args, result):
    binary = shutil.which('codex')
    if not binary:
        raise RuntimeError('Codex CLI not installed')
    version_process = await asyncio.create_subprocess_exec(binary, '--version', stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL)
    version_output, _ = await version_process.communicate()
    result['codex_version'] = version_output.decode().strip()
    with tempfile.TemporaryDirectory(prefix='rushdino-webrtc-') as directory:
        root = Path(directory)
        home, codex_home, tmp = [root / name for name in ['home', 'codex-home', 'tmp']]
        for path in [home, codex_home, tmp]:
            path.mkdir()
        (codex_home / 'config.toml').write_text('cli_auth_credentials_store = "ephemeral"\nweb_search = "disabled"\n[features]\nrealtime_conversation = true\nshell_tool = false\nunified_exec = false\napps = false\nplugins = false\nmulti_agent = false\nimage_generation = false\nview_image = false\ncomputer_use = false\nbrowser_use = false\nin_app_browser = false\n')
        env = {'PATH': str(Path(binary).parent) + ':/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(codex_home), 'TMPDIR': str(tmp), 'LANG': 'en_US.UTF-8', 'SSL_CERT_FILE': '/private/etc/ssl/cert.pem'}
        async with async_playwright() as playwright:
            browser = await playwright.chromium.launch(executable_path=str(args.browser), headless=True, args=['--disable-background-networking', '--disable-component-update', '--autoplay-policy=no-user-gesture-required'], env=env, timeout=15000)
            child = None
            client = None
            try:
                context = await browser.new_context(permissions=[])
                page = await context.new_page()
                sdp = await page.evaluate(OFFER)
                required = ['m=audio ', 'm=application ', 'a=ice-ufrag:', 'a=ice-pwd:', 'a=fingerprint:', 'opus/48000', 'a=sendrecv']
                if not all(value in sdp for value in required):
                    raise RuntimeError('Incomplete browser SDP offer')
                result['offer'] = {'audio': True, 'events_data_channel': True, 'opus': True, 'direction': 'sendrecv', 'ice_dtls': True, 'candidate_count': sdp.count('a=candidate:')}
                result['browser_version'] = browser.version
                result['local_peer_supported'] = True
                if args.loopback:
                    await page.evaluate('''async () => {
                        window.other = new RTCPeerConnection({iceServers: []});
                        const destination = audioContext.createMediaStreamDestination();
                        const oscillator = audioContext.createOscillator();
                        oscillator.frequency.value = 440; oscillator.connect(destination); oscillator.start();
                        other.addTrack(destination.stream.getAudioTracks()[0], destination.stream);
                        await other.setRemoteDescription(pc.localDescription);
                        await other.setLocalDescription(await other.createAnswer());
                        if (other.iceGatheringState !== 'complete') await new Promise(resolve => {
                            other.addEventListener('icegatheringstatechange', () => {
                                if (other.iceGatheringState === 'complete') resolve();
                            });
                        });
                        await pc.setRemoteDescription(other.localDescription);
                    }''')
                    await page.wait_for_function('decodedPeak > 0.01 && recorded.length > 0', timeout=10000)
                    result['peer'] = await page.evaluate(STATS)
                    result['peer_connected'] = result['peer']['connection_state'] == 'connected'
                    result['sdp_answer_received'] = True
                    encoded = await page.evaluate(RECORDING)
                    data = base64.b64decode(encoded or '', validate=True)
                    if not data:
                        raise RuntimeError('No loopback recording')
                    args.out.mkdir(parents=True, exist_ok=True)
                    (args.out / 'loopback.webm').write_bytes(data)
                    result.update({'audio_received': True, 'audio_file': 'loopback.webm', 'recording_bytes': len(data), 'audio_sha256': hashlib.sha256(data).hexdigest(), 'verification': 'local tone loopback; no OAuth or backend request'})
                    await page.evaluate('other.close()')
                    return
                if not args.live:
                    result['verification'] = 'local SDP only; no OAuth or backend request'
                    return
                auth = voice_probe.auth_from(args.credentials_home)
                child = await asyncio.create_subprocess_exec(binary, 'app-server', '--stdio', cwd=root, env=env, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL, limit=2*1024*1024, start_new_session=True)
                client = voice_probe.Client(child)
                client.secret_values = [auth['accessToken'], auth['chatgptAccountId'], sdp]
                client.secret_values.extend(re.findall(r'a=(?:ice-ufrag|ice-pwd):([^\r\n]+)', sdp))
                await client.request('initialize', {'clientInfo': {'name': 'rushdino-webrtc-research', 'version': '0.1'}, 'capabilities': {'experimentalApi': True}})
                await client.send({'method': 'initialized', 'params': {}})
                await client.request('account/login/start', auth)
                result['external_oauth_login_accepted'] = True
                thread = await client.request('thread/start', {'cwd': str(root), 'ephemeral': True, 'sandbox': 'read-only', 'approvalPolicy': 'never', 'baseInstructions': 'Synthetic voice probe. Never delegate, execute tools, read files or perform tasks.', 'runtimeWorkspaceRoots': [str(root)], 'environments': [], 'config': {'web_search': 'disabled'}})
                thread_id = thread['thread']['id']
                await client.request('thread/realtime/start', {'threadId': thread_id, 'outputModality': 'audio', 'version': args.version, 'transport': {'type': 'webrtc', 'sdp': sdp}, 'includeStartupContext': False, 'clientManagedHandoffs': True, 'prompt': 'Synthetic voice connection test. Speak only the exact requested short phrase. Never delegate tasks or call tools.'})
                result['start_accepted'] = True
                deadline = time.monotonic() + 15
                answer = None
                while time.monotonic() < deadline:
                    for event in client.events:
                        if event['method'] == 'thread/realtime/sdp':
                            answer = event['params']['sdp']
                    if answer:
                        break
                    await client.read(timeout=8)
                if not answer:
                    raise RuntimeError('No WebRTC SDP answer')
                result['sdp_answer_received'] = True
                client.secret_values.append(answer)
                client.secret_values.extend(re.findall(r'a=(?:ice-ufrag|ice-pwd):([^\r\n]+)', answer))
                await page.evaluate('(sdp) => pc.setRemoteDescription({type: "answer", sdp})', answer)
                await page.wait_for_function('pc.connectionState === "connected" && channel.readyState === "open"', timeout=15000)
                result['peer_connected'] = True
                await client.request('thread/realtime/appendText', {'threadId': thread_id, 'text': 'Say exactly: Hello RushDino.', 'role': 'user'})
                result['phrase_requested'] = True
                deadline = time.monotonic() + 18
                audio_seen_at = None
                while time.monotonic() < deadline:
                    stats = await page.evaluate(STATS)
                    result['peer'] = {key: client.clean(value) if key in ['transcript', 'peer_error'] and value is not None else value for key, value in stats.items()}
                    if stats['peer_error']:
                        raise RuntimeError(client.clean(stats['peer_error']))
                    if stats['decoded_peak'] > 0.001 and stats['decoded_mean_square'] > 1e-8:
                        audio_seen_at = audio_seen_at or time.monotonic()
                    if audio_seen_at and time.monotonic() - audio_seen_at >= 3:
                        break
                    try:
                        await client.read(timeout=1)
                    except asyncio.TimeoutError:
                        pass
                result['transcript'] = client.clean(''.join(event.get('params', {}).get('delta', '') for event in client.events if event['method'] == 'thread/realtime/transcript/delta'))
                encoded = await page.evaluate(RECORDING)
                data = base64.b64decode(encoded or '', validate=True)
                if not 0 < len(data) <= 4*1024*1024:
                    raise RuntimeError('No bounded WebRTC recording')
                args.out.mkdir(parents=True, exist_ok=True)
                (args.out / 'oauth-voice.webm').write_bytes(data)
                if result.get('peer', {}).get('decoded_peak', 0) <= 0.001 or result.get('peer', {}).get('decoded_mean_square', 0) <= 1e-8:
                    result['recording_file'] = 'oauth-voice.webm'
                    raise RuntimeError('Recording saved but non-silent decoded audio not verified')
                result.update({'audio_received': True, 'audio_file': 'oauth-voice.webm', 'audio_sha256': hashlib.sha256(data).hexdigest(), 'recording_bytes': len(data)})
                await client.request('thread/realtime/stop', {'threadId': thread_id})
                result['stop_accepted'] = True
            except Exception as error:
                raise RuntimeError(client.clean(error) if client else str(error)) from None
            finally:
                if 'page' in locals() and not page.is_closed():
                    try:
                        stats = await page.evaluate(STATS)
                        result['final_peer'] = {key: client.clean(value) if client and key in ['transcript', 'peer_error'] and value is not None else value for key, value in stats.items()}
                        await page.evaluate('pc.close(); localTrack.stop(); audioContext.close()')
                    except Exception:
                        pass
                if client:
                    result['event_methods'] = sorted({event['method'] for event in client.events})
                if child:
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
                await browser.close()
                result['browser_stopped'] = not browser.is_connected()


async def main(args):
    result = {'live': args.live, 'mode': 'live' if args.live else 'loopback' if args.loopback else 'local', 'version': args.version, 'transport': 'webrtc', 'microphone_used': False, 'synthetic_silent_input': True, 'api_key_used': False, 'status': 'failed', 'sdp_answer_received': False, 'peer_connected': False, 'audio_received': False}
    try:
        await asyncio.wait_for(run(args, result), 60)
        result['status'] = 'passed'
    except Exception as error:
        result['error'] = str(error)[:1500] or type(error).__name__
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
    return 0 if result['status'] == 'passed' else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--live', action='store_true', help='Use existing RushDino OAuth; may consume account quota')
    mode.add_argument('--loopback', action='store_true', help='Verify muted browser decoding with a local synthetic tone')
    parser.add_argument('--version', choices=['v1', 'v2', 'v3'], default='v3')
    parser.add_argument('--credentials-home', type=Path, default=Path.home() / '.rushdino')
    parser.add_argument('--browser', type=Path, default=Path('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'))
    parser.add_argument('--out', type=Path, required=True)
    raise SystemExit(asyncio.run(main(parser.parse_args())))
