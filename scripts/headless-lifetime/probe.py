#!/usr/bin/env python3
"""Discriminate macOS launchd/group ownership candidates using disposable jobs."""
import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[2]
SOURCE = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT / 'scripts/headless-confinement'))
from support import profile_text


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def command(argv, logs, timeout=15):
    try:
        result = subprocess.run([str(x) for x in argv], capture_output=True, text=True,
                                timeout=timeout, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired as exc:
        logs.append({'argv': [str(x) for x in argv], 'timeout': timeout,
                     'error': str(exc)})
        raise
    record = {'argv': [str(x) for x in argv], 'exit': result.returncode,
              'stdout': result.stdout[-16000:], 'stderr': result.stderr[-8000:]}
    logs.append(record)
    return record


def signal_identity(binary, identity, signum, logs, stale=False):
    token = list(identity['token'])
    if len(token) != 8 or token[5] != identity['pid'] or token[5] <= 1:
        raise RuntimeError('invalid fixture audit identity')
    if stale:
        token[7] ^= 1
    encoded = ','.join(str(x) for x in token)
    return command([binary, 'observe', encoded] if signum == 0
                   else [binary, 'signal', encoded, str(signum)], logs)


def absent(result):
    try:
        return result['exit'] != 0 and json.loads(result['stdout'])['errno'] == 3
    except (ValueError, KeyError):
        return False


def read_identity(path, deadline):
    while time.monotonic() < deadline:
        try:
            value = json.loads(path.read_text())
            if isinstance(value.get('token'), list):
                return value
        except (FileNotFoundError, json.JSONDecodeError):
            pass
        time.sleep(0.02)
    raise RuntimeError(f'fixture identity missing: {path.name}')


def marker_size(path):
    return path.stat().st_size if path.exists() else 0


def wait_for_effect(path, deadline):
    while time.monotonic() < deadline:
        if marker_size(path) >= 3:
            return
        time.sleep(0.02)
    raise RuntimeError('fixture produced no initial effect')


@contextmanager
def defer_interrupts(record):
    previous = signal.getsignal(signal.SIGINT)
    def remember(_signum, _frame):
        record['interrupted'] = True
    signal.signal(signal.SIGINT, remember)
    try:
        yield
    finally:
        signal.signal(signal.SIGINT, previous)


def case(binary, temp, name, mode, restricted, output, logs, records):
    directory = temp / name
    directory.mkdir()
    profile = directory / 'profile.sb'
    profile.write_text(profile_text(temp, directory, directory / 'unrelated.sock') +
                       ('(deny syscall-unix (syscall-number 147))\n'
                        '(deny syscall-unix (syscall-number 82))\n' if restricted else ''))
    shutil.copy2(profile, output / f'{name}.sb')
    label = f'org.rushdino.validation.lifetime.{uuid.uuid4().hex}'
    service = f'gui/{os.getuid()}/{label}'
    job = directory / 'job.plist'
    spec = {
        'Label': label,
        'ProgramArguments': ['/usr/bin/sandbox-exec', '-f', str(profile),
                             str(binary), 'job', str(directory), mode],
        'AbandonProcessGroup': False, 'RunAtLoad': True, 'KeepAlive': False,
        'ExitTimeOut': 1, 'ProcessType': 'Background',
        'StandardOutPath': str(directory / 'stdout'),
        'StandardErrorPath': str(directory / 'stderr'),
        'EnvironmentVariables': {'PATH': '/usr/bin:/bin', 'HOME': str(directory),
                                 'RUSHDINO_HOME': str(directory)},
    }
    job.write_bytes(plistlib.dumps(spec))
    shutil.copy2(job, output / f'{name}.plist')
    record = {'name': name, 'mode': mode, 'restricted_syscalls': restricted,
              'label': label, 'status': 'HARNESS_LIMITED', 'cleanup': {}}
    records.append(record)
    identities = []
    boot_attempted = False
    try:
        boot_attempted = True
        boot = command(['/bin/launchctl', 'bootstrap', f'gui/{os.getuid()}', job], logs)
        if boot['exit']:
            raise RuntimeError(f"bootstrap failed: {boot['stderr']}")
        deadline = time.monotonic() + 4
        root = read_identity(directory / 'root.json', deadline)
        identities.append(root)
        child = read_identity(directory / 'child.json', deadline)
        identities.append(child)
        record.update(root=root, child=child, child_detached=child['pgid'] != root['pgid'])
        marker = directory / 'marker'
        wait_for_effect(marker, deadline)
        print(f"{name}: ready", flush=True)
        stale = signal_identity(binary, child, 15, logs, stale=True)
        before_stale = marker_size(marker)
        time.sleep(0.15)
        record['stale_identity_rejected'] = absent(stale)
        record['live_identity_survived_stale_signal'] = (
            signal_identity(binary, child, 0, logs)['exit'] == 0
            and marker_size(marker) > before_stale)
        record['marker_before_fault'] = marker_size(marker)
        start = time.monotonic()
        killed = signal_identity(binary, root, 9, logs)
        if killed['exit']:
            raise RuntimeError('could not signal captured root identity')
        time.sleep(5)
        record['marker_at_shutdown_bound'] = marker_size(marker)
        alive = signal_identity(binary, child, 0, logs)
        if alive['exit'] != 0 and not absent(alive):
            raise RuntimeError('child liveness is unknown')
        time.sleep(5)
        record['marker_after_observation'] = marker_size(marker)
        record['elapsed_seconds'] = round(time.monotonic() - start, 3)
        record['measurement_before_fixture_deadline'] = (
            time.clock_gettime_ns(time.CLOCK_MONOTONIC) < child['deadline_ns'])
        record['child_live_after_root_death'] = alive['exit'] == 0
        record['effects_after_shutdown_bound'] = (
            record['marker_after_observation'] > record['marker_at_shutdown_bound'])
        record['status'] = ('NO-GO' if alive['exit'] == 0 or record['effects_after_shutdown_bound']
                            else 'FIXTURE_PASS')
        if not record['measurement_before_fixture_deadline']:
            record['status'] = 'HARNESS_LIMITED'
            record['error'] = 'measurement reached fixture self-expiry deadline'
        if not record['stale_identity_rejected'] or not record['live_identity_survived_stale_signal']:
            record['status'] = 'HARNESS_LIMITED'
            record['error'] = 'audit identity control failed'
    except (Exception, KeyboardInterrupt) as exc:
        record['error'] = f'{type(exc).__name__}: {exc}'
        record['interrupted'] = isinstance(exc, KeyboardInterrupt)
    finally:
        with defer_interrupts(record):
            print(f"{name}: cleanup", flush=True)
            for identity_path in (directory / 'root.json', directory / 'child.json'):
                try:
                    identity = json.loads(identity_path.read_text())
                    if identity not in identities:
                        identities.append(identity)
                except (FileNotFoundError, json.JSONDecodeError):
                    pass
            for identity in identities:
                try:
                    result = signal_identity(binary, identity, 9, logs)
                    record['cleanup'][str(identity['pid'])] = {'signal_exit': result['exit']}
                except (Exception, KeyboardInterrupt) as exc:
                    record['cleanup'][str(identity['pid'])] = {'error': str(exc)}
                    record['interrupted'] = record.get('interrupted', False) or isinstance(exc, KeyboardInterrupt)
            if boot_attempted:
                try:
                    result = command(['/bin/launchctl', 'bootout', service], logs)
                    record['cleanup']['bootout_exit'] = result['exit']
                    check = command(['/bin/launchctl', 'print', service], logs)
                    record['cleanup']['service_absent'] = check['exit'] != 0 and 'Could not find service' in check['stderr']
                except (Exception, KeyboardInterrupt) as exc:
                    record['cleanup']['service_error'] = str(exc)
                    record['interrupted'] = record.get('interrupted', False) or isinstance(exc, KeyboardInterrupt)
            time.sleep(0.2)
            try:
                record['cleanup']['all_identities_gone'] = bool(identities) and all(
                    absent(signal_identity(binary, identity, 0, logs)) for identity in identities)
            except (Exception, KeyboardInterrupt) as exc:
                record['cleanup']['identity_check_error'] = str(exc)
                record['interrupted'] = record.get('interrupted', False) or isinstance(exc, KeyboardInterrupt)
            before = marker_size(directory / 'marker')
            time.sleep(0.15)
            record['cleanup']['effects_stopped'] = marker_size(directory / 'marker') == before
            for name_ in ('stdout', 'stderr'):
                path = directory / name_
                if path.exists():
                    (output / f'{name}.{name_}').write_text(path.read_text()[-8000:])
    return record


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    now = datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S%fZ')
    output = args.output or ROOT / '.scratch/headless-command-interface/validation/lifetime/evidence' / now
    output.mkdir(parents=True, exist_ok=False)
    logs = []
    report = {'schema': 1, 'status': 'HARNESS_LIMITED', 'host': platform.platform(),
              'probe': 'launchd process-group lifetime, with syscall filter candidate',
              'limits_seconds': {'fixture_backstop': 30, 'child_self_expiry': 29, 'startup': 4,
                                 'shutdown_observation_bound': 5, 'observation': 5},
              'sources': {str(p.relative_to(ROOT)): digest(p)
                          for p in [*sorted(SOURCE.glob('*.c')), SOURCE / 'fixture.h', SOURCE / 'probe.py',
                                    ROOT / 'scripts/headless-confinement/support.py']},
              'cases': [], 'production_backend_selected': False}
    temp = None
    try:
        if sys.platform != 'darwin':
            raise RuntimeError('sandbox_unavailable: macOS required')
        temp = Path(tempfile.mkdtemp(prefix='rushdino-lifetime-')).resolve()
        binary = temp / 'fixture'
        build = command(['/usr/bin/xcrun', 'clang', '-Wall', '-Wextra', '-Werror',
                         *sorted(SOURCE.glob('*.c')), '-o', binary], logs, timeout=30)
        if build['exit']:
            raise RuntimeError('fixture compilation failed')
        signed = command(['/usr/bin/codesign', '--force', '--sign', '-', binary], logs)
        verified = command(['/usr/bin/codesign', '--verify', '--strict', binary], logs)
        if signed['exit'] or verified['exit']:
            raise RuntimeError('local ad-hoc signing smoke failed')
        report['binary_sha256'] = digest(binary)
        control = command([binary, 'groups'], logs)
        filter_path = temp / 'syscalls.sb'
        filter_path.write_text('(version 1)\n(allow default)\n'
                               '(deny syscall-unix (syscall-number 147))\n'
                               '(deny syscall-unix (syscall-number 82))\n')
        shutil.copy2(filter_path, output / 'syscalls.sb')
        filtered = command(['/usr/bin/sandbox-exec', '-f', filter_path, binary, 'groups'], logs)
        report['group_controls'] = {'unrestricted': control, 'filtered': filtered}
        if control['exit'] or filtered['exit']:
            raise RuntimeError('group fixture did not complete')
        for name, mode, restricted in [
            ('same-group', 'same', False),
            ('detached', 'detached', False),
            ('restricted-direct', 'detached', True),
            ('restricted-spawn-session', 'spawn-session', True),
            ('restricted-spawn-group', 'spawn-group', True),
        ]:
            result = case(binary, temp, name, mode, restricted, output, logs, report['cases'])
            print(f"{name}: {result['status']}", flush=True)
            if result.get('interrupted'):
                report['interrupted'] = True
                break
    except (Exception, KeyboardInterrupt) as exc:
        report['error'] = f'{type(exc).__name__}: {exc}'
        report['interrupted'] = report.get('interrupted', False) or isinstance(exc, KeyboardInterrupt)
    finally:
        if report['cases']:
            report['cleanup_confirmed'] = all(
                c['cleanup'].get('all_identities_gone')
                and c['cleanup'].get('effects_stopped')
                and c['cleanup'].get('service_absent') for c in report['cases'])
            if report.get('interrupted') and report['cleanup_confirmed']:
                report['status'] = 'INTERRUPTED'
            elif not report['cleanup_confirmed'] or any(c['status'] == 'HARNESS_LIMITED' for c in report['cases']):
                report['status'] = 'HARNESS_LIMITED'
            elif any(c['status'] == 'NO-GO' for c in report['cases']):
                report['status'] = 'NO-GO'
            else:
                report['status'] = 'FIXTURES_PASS_NOT_BACKEND_QUALIFICATION'
        if temp and report['cases'] and not report.get('cleanup_confirmed'):
            report['temporary_directory_retained'] = str(temp)
        elif temp:
            try:
                shutil.rmtree(temp)
                report['temporary_directory_removed'] = not temp.exists()
            except OSError as exc:
                report['cleanup_error'] = str(exc)
                report['status'] = 'HARNESS_LIMITED'
        (output / 'manifest.json').write_text(json.dumps(report, indent=2) + '\n')
        (output / 'commands.jsonl').write_text(''.join(json.dumps(x) + '\n' for x in logs))
        (output / 'replay.txt').write_text('python3 scripts/headless-lifetime/probe.py\n')
        (output / 'SHA256SUMS').write_text(''.join(
            f'{digest(p)}  {p.name}\n' for p in sorted(output.iterdir()) if p.name != 'SHA256SUMS'))
    print(json.dumps({'status': report['status'], 'evidence': str(output)}))
    return 1


if __name__ == '__main__':
    raise SystemExit(main())
