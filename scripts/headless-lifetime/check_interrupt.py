#!/usr/bin/env python3
"""Send real SIGINT after the first job is ready and retain its cleanup evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import time

SOURCE = Path(__file__).resolve().parent
ROOT = SOURCE.parents[1]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--phase", choices=["ready", "cleanup"], default="ready")
    args = parser.parse_args()
    proc = subprocess.Popen([sys.executable, '-u', str(SOURCE / 'probe.py')],
                            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            text=True)
    lines = []
    selector = selectors.DefaultSelector()
    try:
        selector.register(proc.stdout, selectors.EVENT_READ)
        deadline = time.monotonic() + 20
        ready = False
        while time.monotonic() < deadline and proc.poll() is None:
            if selector.select(timeout=0.2):
                line = proc.stdout.readline()
                lines.append(line)
                if line.strip() == f'same-group: {args.phase}':
                    ready = True
                    proc.send_signal(signal.SIGINT)
                    break
        if not ready:
            raise RuntimeError('probe did not reach first fixture readiness')
        stdout, stderr = proc.communicate(timeout=20)
        lines.append(stdout)
        result = json.loads(''.join(lines).strip().splitlines()[-1])
        directory = Path(result['evidence'])
        manifest = json.loads((directory / 'manifest.json').read_text())
        checks = {
            'real_sigint_at_requested_phase': ready,
            'interrupted': manifest['status'] == 'INTERRUPTED',
            'only_first_case_started': [c['name'] for c in manifest['cases']] == ['same-group'],
            'cleanup_confirmed': manifest.get('cleanup_confirmed') is True,
            'temporary_directory_removed': manifest.get('temporary_directory_removed') is True,
        }
        evidence = {'checks': checks, 'passed': all(checks.values()),
                    'phase': args.phase, 'probe_exit': proc.returncode, 'stderr': stderr[-8000:],
                    'source_sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                    'replay': f'python3 scripts/headless-lifetime/check_interrupt.py --phase {args.phase}'}
        path = directory / 'interruption-check.json'
        path.write_text(json.dumps(evidence, indent=2) + '\n')
        with (directory / 'SHA256SUMS').open('a') as stream:
            stream.write(f'{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n')
        print(json.dumps({'passed': evidence['passed'], 'evidence': str(directory)}))
        return 0 if evidence['passed'] else 1
    finally:
        selector.close()
        if proc.poll() is None:
            proc.send_signal(signal.SIGINT)
            try:
                proc.communicate(timeout=35)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.communicate()
        proc.stdout.close()
        proc.stderr.close()


if __name__ == '__main__':
    raise SystemExit(main())
