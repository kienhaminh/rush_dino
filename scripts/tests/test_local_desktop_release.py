"""Exercise release safety at the command boundary with an isolated git remote."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'local-desktop-release.sh'


class LocalDesktopReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / 'repo'
        self.root.mkdir()
        self.bin = Path(self.temp.name) / 'bin'
        self.bin.mkdir()
        self.run_git('init', '-b', 'main')
        self.run_git('config', 'user.email', 'test@example.invalid')
        self.run_git('config', 'user.name', 'Test')
        self.write('Cargo.toml', '[workspace.package]\nversion = "0.1.4"\n')
        self.write('crates/desktop/src/client/backend.rs',
                   'pub const DESKTOP_API_VERSION: u32 = 3;\npub const DESKTOP_API_LEVEL: u32 = 22;\n')
        self.write('scripts/release_compatibility.py', (SCRIPT.parent / 'release_compatibility.py').read_text())
        self.write('crates/desktop/Cargo.toml', '[package]\nversion = "0.1.4"\n')
        self.write('crates/desktop/assets/macos/Info.plist', '''<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>0.1.4</string></dict></plist>''')
        self.write('scripts/package-desktop.sh', '''#!/bin/bash
set -eu
while [[ $# -gt 0 ]]; do if [[ $1 == --output-dir ]]; then out=$2; shift 2; else shift; fi; done
python3 - "$out" <<'PYTAR'
import io,pathlib,sys,tarfile
p=pathlib.Path(sys.argv[1])/'rushdino-desktop-linux-x86_64.tar.gz'
with tarfile.open(p,'w:gz') as t:
    for n in ('RushDino','rushdino'):
        i=tarfile.TarInfo(n); i.size=5; i.mode=0o755; t.addfile(i,io.BytesIO(b'built'))
PYTAR
python3 - "$out" <<'PY'
import hashlib,pathlib,sys
p=pathlib.Path(sys.argv[1])/'rushdino-desktop-linux-x86_64.tar.gz'
p.with_name(p.name+'.sha256').write_text(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+p.name+'\\n')
a=p.with_name('RushDino-Linux-x64.tar.gz'); a.write_bytes(p.read_bytes())
a.with_name(a.name+'.sha256').write_text(hashlib.sha256(a.read_bytes()).hexdigest()+'  '+a.name+'\\n')
PY
''', executable=True)
        self.run_git('add', '.')
        self.run_git('commit', '-m', 'release')
        self.commit = self.run_git('rev-parse', 'HEAD').strip()
        remote = Path(self.temp.name) / 'origin.git'
        subprocess.run(['git', 'clone', '--bare', str(self.root), str(remote)], check=True, capture_output=True)
        self.run_git('remote', 'add', 'origin', str(remote))
        self.state = Path(self.temp.name) / 'release.json'
        self.log = Path(self.temp.name) / 'gh.log'
        self.write_bin('uname', '#!/bin/sh\n[ "$1" = -s ] && echo Linux || echo x86_64\n')
        self.write_bin('cargo', '''#!/bin/bash
set -eu
mkdir -p "$CARGO_TARGET_DIR/release"
printf binary > "$CARGO_TARGET_DIR/release/rushdino"
printf binary > "$CARGO_TARGET_DIR/release/RushDino"
''')
        self.write_bin('gh', """#!/usr/bin/env python3
import hashlib,json,os,pathlib,shutil,subprocess,sys
args=sys.argv[1:]; state=pathlib.Path(os.environ['GH_STATE'])
with open(os.environ['GH_LOG'],'a') as f: f.write(' '.join(args)+'\\n')
def load(): return json.loads(state.read_text()) if state.exists() else None
def save(obj): state.write_text(json.dumps(obj))
def release():
    r=load()
    if r is None: sys.exit('No release')
    r.setdefault('id', 17)
    return r
if args[:2] == ['repo','view']: print('owner/repo')
elif args[0] == 'api':
    if '--slurp' in args:
        r=load(); print(json.dumps([[{**r, 'id': r.get('id', 17)}] if r else []]))
    elif args[-1].endswith('/releases/17'): print(json.dumps(release()))
    else: sys.exit('Unexpected API call')
elif args[:2] == ['release','create']:
    notes = args[args.index('--notes')+1] if '--notes' in args else ''
    save({'id':17,'tag_name':args[2], 'target_commitish':args[args.index('--target')+1], 'draft':True, 'assets':[], 'body': notes})
elif args[:2] == ['release','upload']:
    r=release(); p=pathlib.Path(args[-1]); data=p.read_bytes()
    shutil.copy(p, state.parent / ('asset-' + p.name))
    r['assets'].append({'name':p.name,'size':len(data),'digest':'sha256:'+hashlib.sha256(data).hexdigest()}); save(r)
    if os.environ.get('GH_FAIL_UPLOAD'): sys.exit('Simulated interrupted upload')
elif args[:2] == ['release','download']:
    name=args[args.index('--pattern')+1]; d=pathlib.Path(args[args.index('--dir')+1]); p=d/name
    if os.environ.get('GH_DIFFERENT'): p.write_bytes(b'different')
    else: shutil.copy(state.parent / ('asset-' + name), p)
elif args[:2] == ['release','edit']:
    r=release(); r['draft']=False; save(r)
    subprocess.run(['git','push','origin', r['target_commitish']+':refs/tags/'+r['tag_name']],check=True,stdout=subprocess.DEVNULL)
else: sys.exit('Unexpected gh action')
""")
        self.env = {**os.environ, 'PATH': str(self.bin) + os.pathsep + os.environ['PATH'],
                    'GH_STATE': str(self.state), 'GH_LOG': str(self.log)}
        self.script = self.root / 'scripts/local-desktop-release.sh'
        self.script.write_bytes(SCRIPT.read_bytes())
        self.script.chmod(0o755)

    def write(self, name, content, executable=False):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
        if executable:
            path.chmod(0o755)

    def write_bin(self, name, content):
        path = self.bin / name
        path.write_text(content)
        path.chmod(0o755)

    def run_git(self, *args):
        return subprocess.run(['git', *args], cwd=self.root, check=True, text=True, capture_output=True).stdout

    def run_release(self, version='v0.1.4'):
        return subprocess.run([str(self.script), version, self.commit], cwd=self.root,
                              env=self.env, text=True, capture_output=True)

    def test_create_promote_and_resume_using_release_id(self):
        self.write('crates/desktop/src/client/backend.rs', 'dirty local checkout')
        first = self.run_release()
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        release = json.loads(self.state.read_text())
        self.assertFalse(release['draft'])
        self.assertEqual(len(release['assets']), 5)
        metadata = self.state.parent / 'asset-rushdino-compatibility.json'
        self.assertEqual(json.loads(metadata.read_bytes()), {
            'schema': 1, 'kind': 'desktop', 'version': '0.1.4', 'apiVersion': 3, 'apiLevel': 22,
        })
        before = self.log.read_text()
        self.assertIn('repos/owner/repo/releases/17', before)
        self.assertIn('--draft=false --latest=false', before)
        second = self.run_release()
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        after = self.log.read_text()[len(before):]
        self.assertNotIn('release upload', after)
        self.assertNotIn('release create', after)
        self.assertEqual(after.count('release download'), 5)

    def test_resume_draft_after_interrupted_upload(self):
        self.env['GH_FAIL_UPLOAD'] = '1'
        first = self.run_release()
        self.assertNotEqual(first.returncode, 0)
        self.assertTrue(json.loads(self.state.read_text())['draft'])
        self.assertEqual(len(json.loads(self.state.read_text())['assets']), 1)
        del self.env['GH_FAIL_UPLOAD']
        second = self.run_release()
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        release = json.loads(self.state.read_text())
        self.assertFalse(release['draft'])
        self.assertEqual(len(release['assets']), 5)

    def test_version_mismatch_fails_before_publication(self):
        result = self.run_release('v0.1.5')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Version mismatch', result.stderr)
        self.assertNotIn('release upload', self.log.read_text())

    def test_existing_asset_with_different_bytes_is_never_overwritten(self):
        self.state.write_text(json.dumps({'tag_name': 'desktop-v0.1.4', 'target_commitish': self.commit,
            'draft': True, 'assets': [{'name': 'rushdino-desktop-linux-x86_64.tar.gz'}]}))
        self.env['GH_DIFFERENT'] = '1'
        result = self.run_release()
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('Published asset differs', result.stderr)
        self.assertNotIn('release upload', self.log.read_text())

    def test_existing_release_wrong_target_fails_before_upload(self):
        self.state.write_text(json.dumps({'tag_name': 'desktop-v0.1.4', 'target_commitish': 'bad',
                                         'draft': True, 'assets': []}))
        result = self.run_release()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('target commit does not match', result.stderr)
        self.assertNotIn('release upload', self.log.read_text())

    def test_release_notes_include_changelog_and_compare_link(self):
        self.write(
            'scripts/changelog.py',
            (SCRIPT.parent / 'changelog.py').read_text(encoding='utf-8'),
            executable=True,
        )
        self.write(
            'CHANGELOG.md',
            '# Changelog\n\n'
            '## Unreleased\n\n'
            '## v0.1.4 (2026-12-26)\n\n'
            '* Desktop: keep sent messages in place\n\n'
            '## v0.1.3 (2026-12-25)\n\n'
            '* Desktop: earlier release\n',
        )
        self.run_git('add', 'CHANGELOG.md', 'scripts/changelog.py')
        self.run_git('commit', '-m', 'Add changelog for release')
        self.commit = self.run_git('rev-parse', 'HEAD').strip()
        self.run_git('push', 'origin', 'main')

        result = self.run_release('v0.1.4')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        release = json.loads(self.state.read_text())
        self.assertIn("## What's Changed", release['body'])
        self.assertIn('* Desktop: keep sent messages in place', release['body'])
        self.assertIn(
            '**Full Changelog**: https://github.com/owner/repo/compare/desktop-v0.1.3...desktop-v0.1.4',
            release['body'],
        )
        self.assertIn('## Downloads', release['body'])


if __name__ == '__main__':
    unittest.main()
