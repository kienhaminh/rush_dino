#!/usr/bin/env python3
"""Check synthetic audio-to-user-transcript over Codex app-server WebRTC."""

import argparse
import asyncio
import base64
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import signal
import tempfile
import time

from playwright.async_api import async_playwright


ROOT = Path(__file__).resolve().parents[2]
ARTIFACT_ROOT = ROOT / 'docs/research/oauth-dictation'
TARGET = 'Hello RushDino.'
spec = importlib.util.spec_from_file_location('voice_probe', Path(__file__).with_name('oauth-voice-probe.py'))
voice_probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice_probe)


OFFER = r"""async ({wav}) => {
    window.pc = new RTCPeerConnection({iceServers: []});
    window.audioContext = new AudioContext();
    const destination = audioContext.createMediaStreamDestination();
    window.localTrack = destination.stream.getAudioTracks()[0];
    pc.addTrack(localTrack, destination.stream);
    window.channel = pc.createDataChannel('oai-events');
    window.safeEvents = [];
    window.userInputIds = new Set();
    window.inputTranscriptGroups = new Map();
    window.eventMarkers = [];
    window.inputEnded = false;
    window.remoteTrack = null;
    window.decodedSamples = 0;
    window.decodedEnergy = 0;
    window.decodedPeak = 0;
    const allowedRoles = new Set(['user', 'assistant', 'system', 'developer', 'tool', 'function', 'input', 'output']);
    const safeName = value => typeof value === 'string' && /^[a-zA-Z0-9_.-]{1,100}$/.test(value) ? value : 'other';
    function shape(value, path = '', depth = 0, output = []) {
        if (depth > 4 || output.length >= 80 || value == null) return output;
        if (Array.isArray(value)) {
            if (value.length) shape(value[0], path + '[]', depth + 1, output);
            return output;
        }
        if (typeof value !== 'object') return output;
        for (const key of Object.keys(value).sort()) {
            if (!/^[A-Za-z][A-Za-z0-9_.-]{0,60}$/.test(key)) continue;
            const next = path ? path + '.' + key : key;
            output.push(next);
            shape(value[key], next, depth + 1, output);
            if (output.length >= 80) break;
        }
        return output;
    }
    function roles(value, path = '', depth = 0, output = []) {
        if (depth > 4 || value == null) return output;
        if (Array.isArray(value)) { for (const item of value.slice(0, 4)) roles(item, path, depth + 1, output); return output; }
        if (typeof value !== 'object') return output;
        for (const [key, item] of Object.entries(value)) {
            if ((key === 'role' || key === 'speaker') && typeof item === 'string')
                output.push({path: (path ? path + '.' : '') + key, value: allowedRoles.has(item.toLowerCase()) ? item.toLowerCase() : 'other'});
            else if (item && typeof item === 'object') roles(item, (path ? path + '.' : '') + key, depth + 1, output);
        }
        return output.slice(0, 12);
    }
    function transcriptValue(event) {
        for (const key of ['transcript', 'delta', 'text'])
            if (typeof event[key] === 'string') return {field: key, value: event[key]};
        return null;
    }
    function safeText(value) {
        if (typeof value !== 'string' || value.length > 120 || /[\u0000-\u001f\u007f]/.test(value)) return '[unavailable]';
        return value;
    }
    window.safeText = safeText;
    function markerValues(value, depth = 0, found = []) {
        if (depth > 4 || found.length >= 12 || value == null) return found;
        if (Array.isArray(value)) { for (const item of value.slice(0, 8)) markerValues(item, depth + 1, found); return found; }
        if (typeof value !== 'object') return found;
        for (const [key, item] of Object.entries(value)) {
            if ((key === 'type' || key === 'method' || key === 'kind') && typeof item === 'string' && /tool|function_call|handoff|delegat|approval/i.test(item))
                found.push(item.toLowerCase().replace(/[^a-z0-9_.-]/g, '').slice(0, 80));
            else if (item && typeof item === 'object') markerValues(item, depth + 1, found);
        }
        return found;
    }
    channel.onmessage = ({data}) => {
        let event;
        try { event = JSON.parse(data); } catch (_) { safeEvents.push({type: 'non_json', keys: [], key_paths: [], roles: []}); return; }
        const type = safeName(event.type);
        const eventRoles = roles(event);
        const roleUser = eventRoles.some(role => role.value === 'user');
        const item = event.item && typeof event.item === 'object' ? event.item : null;
        const itemAudio = item && item.role === 'user' && Array.isArray(item.content) &&
            item.content.some(content => content && typeof content.type === 'string' && /input_audio/.test(content.type));
        if (['conversation.item.created', 'conversation.item.added', 'conversation.item.done'].includes(type) && itemAudio && typeof item.id === 'string') userInputIds.add(item.id);
        const transcriptEvent = /transcri/i.test(type);
        const inputOnlyType = /input_audio.*transcri|transcri.*input_audio/i.test(type);
        const associated = typeof event.item_id === 'string' && userInputIds.has(event.item_id);
        const inputTranscript = transcriptEvent && (roleUser || (inputOnlyType && associated));
        const value = inputTranscript ? transcriptValue(event) : null;
        if (inputTranscript && value) {
            const groupKey = typeof event.item_id === 'string' ? event.item_id : 'explicit-user-input';
            let group = inputTranscriptGroups.get(groupKey);
            if (!group) { group = {types: [], text: '', complete: false}; inputTranscriptGroups.set(groupKey, group); }
            if (!group.types.includes(type)) group.types.push(type);
            const fieldValue = value.value;
            if (/\.delta$/.test(type) || /_delta$/.test(type)) group.text += fieldValue;
            else if (/complete|\.done$|_done$/.test(type)) { group.text = fieldValue; group.complete = true; }
            else group.text = fieldValue;
        }
        const markers = markerValues(event);
        eventMarkers.push(...markers);
        safeEvents.push({type, keys: Object.keys(event).filter(key => /^[A-Za-z][A-Za-z0-9_.-]{0,60}$/.test(key)).sort(),
            key_paths: shape(event), roles: eventRoles, user_input_item: Boolean(itemAudio),
            associated_user_input: Boolean(associated), input_transcript: Boolean(inputTranscript),
            transcript_field: value?.field || null, transcript_text: value ? safeText(value.value) : null, markers});
    };
    window.syntheticInput = async audioBase64 => {
        const binary = atob(audioBase64);
        const bytes = new Uint8Array(binary.length);
        for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
        const audio = await audioContext.decodeAudioData(bytes.buffer);
        const source = audioContext.createBufferSource();
        source.buffer = audio;
        source.connect(destination);
        source.onended = () => { window.inputEnded = true; };
        await audioContext.resume();
        source.start();
        return {channels: audio.numberOfChannels, sample_rate: audio.sampleRate, duration_seconds: audio.duration};
    };
    window.observeTrack = ({track}) => {
        window.remoteTrack = track;
        const source = audioContext.createMediaStreamSource(new MediaStream([track]));
        const processor = audioContext.createScriptProcessor(2048, 2, 1);
        processor.onaudioprocess = ({inputBuffer}) => {
            for (let c = 0; c < inputBuffer.numberOfChannels; c++) {
                const samples = inputBuffer.getChannelData(c);
                for (const sample of samples) { decodedPeak = Math.max(decodedPeak, Math.abs(sample)); decodedEnergy += sample * sample; }
                decodedSamples += samples.length;
            }
        };
        const mute = audioContext.createGain(); mute.gain.value = 0;
        source.connect(processor); processor.connect(mute); mute.connect(audioContext.destination);
        const consumer = document.createElement('audio');
        consumer.muted = true; consumer.autoplay = true; consumer.srcObject = new MediaStream([track]);
        document.body.appendChild(consumer); consumer.play().catch(() => {});
    };
    pc.ontrack = window.observeTrack;
    await audioContext.resume();
    await pc.setLocalDescription(await pc.createOffer());
    if (pc.iceGatheringState !== 'complete') await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error('ice_timeout')), 7000);
        pc.addEventListener('icegatheringstatechange', () => {
            if (pc.iceGatheringState === 'complete') { clearTimeout(timer); resolve(); }
        });
    });
    return pc.localDescription.sdp;
}"""


STATS = r"""() => ({
    connection_state: pc.connectionState,
    ice_state: pc.iceConnectionState,
    data_channel_state: channel.readyState,
    decoded_samples: decodedSamples,
    decoded_peak: decodedPeak,
    decoded_mean_square: decodedSamples ? decodedEnergy / decodedSamples : 0,
    remote_track_state: remoteTrack?.readyState || null,
    input_ended: inputEnded,
    data_channel_events: safeEvents,
    input_transcripts: [...inputTranscriptGroups.values()].map(group => ({types: group.types, text: safeText(group.text), complete: group.complete})),
    event_markers: [...new Set(eventMarkers)]
})"""


def safe_string(value, pattern=r'[A-Za-z0-9_./-]{1,120}'):
    return value if isinstance(value, str) and re.fullmatch(pattern, value) else 'other'


def key_paths(value, prefix='', depth=0, out=None):
    out = [] if out is None else out
    if depth > 4 or len(out) >= 80 or value is None:
        return out
    if isinstance(value, list):
        if value:
            key_paths(value[0], prefix + '[]', depth + 1, out)
    elif isinstance(value, dict):
        for key in sorted(value):
            if not re.fullmatch(r'[A-Za-z][A-Za-z0-9_.-]{0,60}', str(key)):
                continue
            path = f'{prefix}.{key}' if prefix else key
            out.append(path)
            key_paths(value[key], path, depth + 1, out)
            if len(out) >= 80:
                break
    return out


def roles_in(value, prefix='', depth=0, out=None):
    allowed = {'user', 'assistant', 'system', 'developer', 'tool', 'function', 'input', 'output'}
    out = [] if out is None else out
    if depth > 4 or len(out) >= 12 or value is None:
        return out
    if isinstance(value, list):
        for item in value[:4]:
            roles_in(item, prefix, depth + 1, out)
    elif isinstance(value, dict):
        for key, item in value.items():
            path = f'{prefix}.{key}' if prefix else key
            if key in {'role', 'speaker'} and isinstance(item, str):
                out.append({'path': path, 'value': item.lower() if item.lower() in allowed else 'other'})
            elif isinstance(item, (dict, list)):
                roles_in(item, path, depth + 1, out)
    return out


def transcript_fields(value, prefix='', depth=0, out=None):
    out = [] if out is None else out
    if depth > 4 or len(out) >= 8:
        return out
    if isinstance(value, list):
        for item in value[:4]:
            transcript_fields(item, prefix + '[]', depth + 1, out)
    elif isinstance(value, dict):
        for key, item in value.items():
            path = f'{prefix}.{key}' if prefix else key
            if key in {'transcript', 'delta', 'text'} and isinstance(item, str):
                out.append((path, item))
            elif isinstance(item, (dict, list)):
                transcript_fields(item, path, depth + 1, out)
    return out


def markers_in(value, depth=0, out=None):
    out = [] if out is None else out
    if depth > 4 or len(out) >= 12:
        return out
    if isinstance(value, list):
        for item in value[:8]:
            markers_in(item, depth + 1, out)
    elif isinstance(value, dict):
        for key, item in value.items():
            if key in {'type', 'method', 'kind'} and isinstance(item, str) and re.search(r'tool|function_call|handoff|delegat|approval', item, re.I):
                out.append(re.sub(r'[^a-z0-9_.-]', '', item.lower())[:80])
            elif isinstance(item, (dict, list)):
                markers_in(item, depth + 1, out)
    return out


def safe_event_summaries(client):
    summaries = []
    for event in client.events:
        method = safe_string(event.get('method'))
        params = event.get('params', {})
        params = params if isinstance(params, (dict, list)) else {}
        roles = roles_in(params)
        is_transcript = 'transcript' in method.lower()
        is_user = any(item['value'] == 'user' for item in roles)
        text_parts = transcript_fields(params) if is_transcript and is_user else []
        summaries.append({
            'method': method,
            'params_keys': sorted(key for key in params if isinstance(params, dict) and re.fullmatch(r'[A-Za-z][A-Za-z0-9_.-]{0,60}', key)),
            'params_key_paths': key_paths(params),
            'roles': roles,
            'user_transcript_event': bool(is_transcript and is_user and text_parts),
            'transcript_fields': [{'path': safe_string(path, r'[A-Za-z0-9_.\[\]-]{1,200}'), 'text': text[:120] if len(text) <= 120 and not re.search(r'[\x00-\x1f\x7f]', text) else '[unavailable]'} for path, text in text_parts],
            'markers': sorted(set(markers_in(params) + (['protocol_marker'] if re.search(r'tool|function_call|handoff|delegat|approval', method, re.I) else [])))
        })
    return summaries


def source_fingerprints(home):
    return {name: hashlib.sha256((home / name).read_bytes()).hexdigest() for name in ('config.toml', 'credentials.toml')}


async def offer_page(args, audio_b64, playwright):
    browser = None
    context = None
    page = None
    browser = await playwright.chromium.launch(executable_path=str(args.browser), headless=True,
        args=['--disable-background-networking', '--disable-component-update', '--autoplay-policy=no-user-gesture-required'], timeout=12000)
    try:
        context = await browser.new_context(permissions=[])
        page = await context.new_page()
        sdp = await page.evaluate(OFFER, {'wav': audio_b64})
        required = ['m=audio ', 'm=application ', 'a=ice-ufrag:', 'a=ice-pwd:', 'a=fingerprint:', 'opus/48000', 'a=sendrecv']
        result = {'offer_valid': all(line in sdp for line in required), 'offer_opus': 'opus/48000' in sdp,
            'candidate_count': sdp.count('a=candidate:')}
        if not result['offer_valid']:
            raise RuntimeError('invalid_offer')
        result['sdp'] = sdp
        return result, browser, context, page
    except Exception:
        if browser:
            await browser.close()
        raise


async def local_check(args, result, audio_b64):
    async with async_playwright() as playwright:
        info, browser, context, page = await offer_page(args, audio_b64, playwright)
        sdp = info.pop('sdp')
        try:
            await page.evaluate(r"""async sdp => {
            window.other = new RTCPeerConnection({iceServers: []});
            other.ontrack = window.observeTrack;
            await other.setRemoteDescription({type: 'offer', sdp});
            await other.setLocalDescription(await other.createAnswer());
            if (other.iceGatheringState !== 'complete') await new Promise((resolve, reject) => {
                const timer = setTimeout(() => reject(new Error('ice_timeout')), 7000);
                other.addEventListener('icegatheringstatechange', () => {
                    if (other.iceGatheringState === 'complete') { clearTimeout(timer); resolve(); }
                });
            });
            await pc.setRemoteDescription(other.localDescription);
            }""", sdp)
            await page.wait_for_function("pc.connectionState === 'connected' && other.connectionState === 'connected' && channel.readyState === 'open'", timeout=9000)
            info['peer_connected'] = True
            decoded = await page.evaluate('(audio) => syntheticInput(audio)', audio_b64)
            await page.wait_for_function('inputEnded && decodedPeak > 0.001 && decodedSamples > 1000', timeout=10000)
            stats = await page.evaluate(STATS)
            info.update({'wav_decoded': True, 'local_non_silent_audio_received': stats['decoded_peak'] > 0.001 and stats['decoded_mean_square'] > 1e-8,
                'decoded_peak': round(stats['decoded_peak'], 6), 'decoded_mean_square': round(stats['decoded_mean_square'], 8),
                'decoded_samples': stats['decoded_samples'], 'input_duration_seconds': round(decoded['duration_seconds'], 3),
                'data_channel_open': stats['data_channel_state'] == 'open', 'verification': 'local WebRTC loopback; no OAuth or backend request'})
            if not info['local_non_silent_audio_received']:
                raise RuntimeError('silent_local_loopback')
            return info
        finally:
            try:
                await page.evaluate('pc.close(); other.close(); localTrack.stop(); audioContext.close()')
            except Exception:
                pass
            await context.close()
            await browser.close()


async def live_check(args, result, audio_b64):
    binary = shutil.which('codex')
    if not binary:
        raise RuntimeError('cli_missing')
    auth = voice_probe.auth_from(args.credentials_home)
    before = source_fingerprints(args.credentials_home)
    result['codex_version'] = 'codex-cli 0.157.1' if '0.157.1' in binary else 'available'
    with tempfile.TemporaryDirectory(prefix='rushdino-dictation-') as directory:
        root = Path(directory)
        home, codex_home, tmp = [root / name for name in ('home', 'codex-home', 'tmp')]
        for path in (home, codex_home, tmp):
            path.mkdir()
        (codex_home / 'config.toml').write_text('cli_auth_credentials_store = "ephemeral"\nweb_search = "disabled"\n[features]\nrealtime_conversation = true\nshell_tool = false\nunified_exec = false\napps = false\nplugins = false\nmulti_agent = false\nimage_generation = false\nview_image = false\ncomputer_use = false\nbrowser_use = false\nin_app_browser = false\n')
        env = {'PATH': str(Path(binary).parent) + ':/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(home), 'CODEX_HOME': str(codex_home), 'TMPDIR': str(tmp), 'LANG': 'en_US.UTF-8', 'SSL_CERT_FILE': '/private/etc/ssl/cert.pem'}
        client = None
        child = None
        browser = None
        context = None
        page = None
        thread_id = None
        session_started = False
        playwright = None
        try:
            playwright = await async_playwright().start()
            browser = await playwright.chromium.launch(executable_path=str(args.browser), headless=True,
                args=['--disable-background-networking', '--disable-component-update', '--autoplay-policy=no-user-gesture-required'], env=env, timeout=12000)
            context = await browser.new_context(permissions=[])
            page = await context.new_page()
            sdp = await page.evaluate(OFFER, {'wav': audio_b64})
            required = ['m=audio ', 'm=application ', 'a=ice-ufrag:', 'a=ice-pwd:', 'a=fingerprint:', 'opus/48000', 'a=sendrecv']
            if not all(part in sdp for part in required):
                raise RuntimeError('invalid_offer')
            result['offer'] = {'audio': True, 'events_channel': True, 'opus': True, 'direction': 'sendrecv', 'candidate_count': sdp.count('a=candidate:')}
            result['browser_version'] = browser.version
            result['local_peer_supported'] = True
            child = await asyncio.create_subprocess_exec(binary, 'app-server', '--stdio', cwd=root, env=env,
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
                limit=2 * 1024 * 1024, start_new_session=True)
            client = voice_probe.Client(child)
            client.secret_values = [auth['accessToken'], auth['chatgptAccountId'], sdp]
            client.secret_values.extend(re.findall(r'a=(?:ice-ufrag|ice-pwd):([^\r\n]+)', sdp))
            await client.request('initialize', {'clientInfo': {'name': 'rushdino-dictation-research', 'version': '0.1'}, 'capabilities': {'experimentalApi': True}})
            await client.send({'method': 'initialized', 'params': {}})
            await client.request('account/login/start', auth)
            result['external_oauth_login_accepted'] = True
            thread = await client.request('thread/start', {'cwd': str(root), 'ephemeral': True, 'sandbox': 'read-only',
                'approvalPolicy': 'never', 'baseInstructions': 'Synthetic audio transcription probe. Never delegate, execute tools, read files, request approval, or hand off.',
                'runtimeWorkspaceRoots': [str(root)], 'environments': [], 'config': {'web_search': 'disabled'}})
            thread_id = thread['thread']['id']
            await client.request('thread/realtime/start', {'threadId': thread_id, 'outputModality': 'audio', 'version': 'v3',
                'transport': {'type': 'webrtc', 'sdp': sdp}, 'includeStartupContext': False, 'clientManagedHandoffs': True,
                'prompt': 'Transcribe the incoming audio exactly and output only its transcription as text. Do not answer the speaker. Never use tools, delegate, request approval, or hand off.'})
            session_started = True
            result['start_accepted'] = True
            answer = None
            answer_deadline = time.monotonic() + 15
            while time.monotonic() < answer_deadline and answer is None:
                for event in client.events:
                    if event.get('method') == 'thread/realtime/sdp':
                        params = event.get('params', {})
                        if isinstance(params, dict) and isinstance(params.get('sdp'), str):
                            answer = params['sdp']
                            break
                if answer is None:
                    await client.read(timeout=2)
            if not answer:
                raise RuntimeError('no_answer')
            client.secret_values.append(answer)
            client.secret_values.extend(re.findall(r'a=(?:ice-ufrag|ice-pwd):([^\r\n]+)', answer))
            await page.evaluate('(sdp) => pc.setRemoteDescription({type: "answer", sdp})', answer)
            await page.wait_for_function("pc.connectionState === 'connected' && channel.readyState === 'open'", timeout=12000)
            result['peer_connected'] = True
            await page.evaluate('(audio) => syntheticInput(audio)', audio_b64)
            result['audio_track_started'] = True
            deadline = time.monotonic() + 22
            last_text = ''
            last_change = time.monotonic()
            while time.monotonic() < deadline:
                peer = await page.evaluate(STATS)
                app_events = safe_event_summaries(client)
                if peer['event_markers'] or any(item['markers'] for item in app_events):
                    result['unexpected_tool_or_handoff_event'] = True
                    raise RuntimeError('tool_or_handoff_event')
                data_user = [item for item in peer['input_transcripts'] if item.get('text') not in ('', '[unavailable]')]
                app_user = []
                app_final = []
                for item in app_events:
                    if not item['user_transcript_event']:
                        continue
                    values = [field['text'] for field in item['transcript_fields'] if field['text'] != '[unavailable]']
                    if item['method'].endswith(('/done', '/completed')):
                        app_final = values
                    else:
                        app_user.extend(values)
                combined = ''.join(item['text'] for item in data_user)
                if not combined:
                    combined = ''.join(app_final or app_user)
                complete = any(item.get('complete') for item in data_user) or any(
                    event['user_transcript_event'] and event['method'].endswith(('/done', '/completed')) for event in app_events)
                now = time.monotonic()
                if combined != last_text:
                    last_text = combined
                    last_change = now
                if peer['input_ended'] and combined and (complete or now - last_change >= 1.5):
                    break
                try:
                    await client.read(timeout=0.6)
                except asyncio.TimeoutError:
                    pass
            peer = await page.evaluate(STATS)
            app_events = safe_event_summaries(client)
            result['data_channel_events'] = peer['data_channel_events']
            result['input_transcript_events'] = [event for event in app_events if 'transcript' in event['method'].lower()]
            result['input_transcripts'] = peer['input_transcripts']
            result['user_transcript_text'] = last_text[:120] if len(last_text) <= 120 else '[unavailable]'
            result['user_transcript_role'] = 'user' if peer['input_transcripts'] and any(item.get('text') == TARGET for item in peer['input_transcripts']) else (
                'user' if any(event['user_transcript_event'] for event in app_events) else None)
            result['transcript_exact'] = result['user_transcript_role'] == 'user' and result['user_transcript_text'] == TARGET
            result['transcript_source'] = 'webrtc_data_channel_user_input' if peer['input_transcripts'] else (
                'app_server_transcript_notification_role_user' if any(event['user_transcript_event'] for event in app_events) else None)
            result['event_methods'] = sorted({safe_string(event.get('method')) for event in client.events})
            result['data_channel_event_types'] = sorted({event['type'] for event in peer['data_channel_events']})
            result['no_tool_or_handoff_events'] = not peer['event_markers'] and not any(item['markers'] for item in app_events)
            if not result['transcript_exact']:
                raise RuntimeError('no_exact_user_transcript')
            result['audio_track_non_silent'] = True
            result['data_channel_open'] = True
            result['verification'] = 'synthetic WAV over browser WebRTC audio track; no transcript text/audio RPC'
        finally:
            if session_started and client and thread_id:
                try:
                    await asyncio.wait_for(client.request('thread/realtime/stop', {'threadId': thread_id}), 1.8)
                    result['stop_accepted'] = True
                except Exception:
                    result['stop_accepted'] = False
            if page and not page.is_closed():
                try:
                    await page.evaluate('pc.close(); localTrack.stop(); audioContext.close()')
                except Exception:
                    pass
            if context:
                try:
                    await asyncio.wait_for(context.close(), 2)
                except Exception:
                    pass
            if browser:
                try:
                    await asyncio.wait_for(browser.close(), 3)
                except Exception:
                    pass
            if child:
                try:
                    child.stdin.close()
                except Exception:
                    pass
                try:
                    os.killpg(child.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                try:
                    await asyncio.wait_for(child.wait(), 2)
                except asyncio.TimeoutError:
                    try:
                        os.killpg(child.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    await child.wait()
                result['process_stopped'] = child.returncode is not None
            if client:
                result['event_methods'] = sorted({safe_string(event.get('method')) for event in client.events})
            result['ephemeral_auth_file_absent'] = not (codex_home / 'auth.json').exists()
            result['browser_stopped'] = not browser.is_connected() if browser else True
            if playwright:
                await playwright.stop()
            result['source_oauth_files_unchanged'] = before == source_fingerprints(args.credentials_home)


async def main(args):
    result = {'mode': args.mode, 'live': args.mode == 'live', 'version': 'v3', 'transport': 'webrtc', 'output_modality': 'audio',
        'microphone_used': False, 'api_key_used': False, 'append_text_used': False, 'append_audio_used': False,
        'status': 'failed', 'failure_stage': 'input_fixture'}
    if not args.audio.is_file() or args.audio.stat().st_size > 4 * 1024 * 1024:
        result['failure_kind'] = 'missing_or_oversized_fixture'
    else:
        raw = args.audio.read_bytes()
        result.update({'input_fixture': args.audio.name, 'input_bytes': len(raw), 'input_sha256': hashlib.sha256(raw).hexdigest()})
        audio_b64 = base64.b64encode(raw).decode('ascii')
        try:
            args.out.mkdir(parents=True, exist_ok=True)
            args.out.resolve().relative_to(ARTIFACT_ROOT.resolve())
            if args.mode == 'local':
                result['failure_stage'] = 'browser_loopback'
                loopback = await asyncio.wait_for(local_check(args, result, audio_b64), 35)
                result.update(loopback)
                result['status'] = 'passed'
            else:
                result['failure_stage'] = 'oauth_webrtc_session'
                await asyncio.wait_for(live_check(args, result, audio_b64), 54)
                result['status'] = 'passed'
        except Exception as error:
            result['failure_kind'] = 'timeout' if isinstance(error, asyncio.TimeoutError) else type(error).__name__
    args.out.mkdir(parents=True, exist_ok=True)
    if result['status'] == 'passed':
        result.pop('failure_stage', None)
    (args.out / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
    return 0 if result['status'] == 'passed' else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--mode', choices=['local', 'live'], default='local')
    parser.add_argument('--audio', type=Path, default=ARTIFACT_ROOT / 'input.wav')
    parser.add_argument('--credentials-home', type=Path, default=Path.home() / '.rushdino')
    parser.add_argument('--browser', type=Path, default=Path('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'))
    parser.add_argument('--out', type=Path, default=None)
    parsed = parser.parse_args()
    if parsed.out is None:
        parsed.out = ARTIFACT_ROOT / parsed.mode
    raise SystemExit(asyncio.run(main(parsed)))
