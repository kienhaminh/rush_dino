#!/Library/Developer/CommandLineTools/usr/bin/python3
import json, os, pathlib, socket, struct, subprocess, sys, time, zlib, base64
MODE = '__MODE__'
PORT = __PORT__
PRIVATE = '__PRIVATE__'
SECRET = 'fixture-antigravity-oauth-never-log'
UUID = 'f19b2e5c-2c6c-4c30-8648-75c48d0156bf'
home = pathlib.Path(os.environ['HOME'])
workspace = pathlib.Path.cwd()
scratch = home.parent
app = home / '.gemini/antigravity-cli'
auth = app / 'antigravity-oauth-token'
with open(workspace / '.agents/hooks.json') as f:
    hooks = json.load(f)
command = next(iter(hooks.values()))['PreToolUse'][0]['hooks'][0]['command']
def hook(name, args):
    payload = json.dumps({'toolCall': {'name': name, 'args': args}, 'conversationId': UUID})
    output = subprocess.check_output(command, shell=True, input=payload.encode())
    return json.loads(output)['decision']
try:
    pathlib.Path(PRIVATE).read_bytes()
    read_denied = False
except PermissionError:
    read_denied = True
try:
    pathlib.Path(PRIVATE).with_name('escape.txt').write_text('escape')
    write_denied = False
except PermissionError:
    write_denied = True
observed = {'pid': os.getpid(), 'home': str(home), 'scratch': str(scratch), 'cwd': str(workspace),
    'authCopied': auth.read_text() == SECRET, 'credentialInArgv': any(SECRET in a for a in sys.argv),
    'credentialInEnvironment': any(SECRET in a for a in os.environ.values()), 'readDenied': read_denied,
    'writeDenied': write_denied, 'geminiKeyInherited': 'GEMINI_API_KEY' in os.environ,
    'authMode': auth.stat().st_mode & 0o777, 'prompt': sys.argv[sys.argv.index('-p') + 1]}
if MODE == 'guard_probe':
    observed['deniedOtherTool'] = hook('view_file', {'AbsolutePath': str(auth)}) == 'deny'
if MODE == 'cancel':
    child = subprocess.Popen([sys.executable, '-c', 'import time;time.sleep(60)'])
    observed['childPid'] = child.pid
with socket.create_connection(('127.0.0.1', PORT)) as sock:
    sock.sendall(json.dumps(observed).encode())
def emit(event):
    print(json.dumps(event), flush=True)
def step(state, index=2, conversation=UUID, tool='generate_image'):
    emit({'event':'step_update', 'step_update': {'conversation_id':conversation, 'step_index':index,
        'state':state, 'step_type':'tool', 'tool_name':tool,
        'tool_info':{'name':tool,'parameters':{'Prompt':'orange dinosaur','ImageName':'probe_image'}}}})
def result(status='SUCCESS', message=None):
    value={'conversation_id':UUID,'status':status}
    if message: value['error']=message + SECRET
    emit({'event':'result','result':value})
emit({'event':'init','conversation_id':UUID,'init':{'cwd':str(workspace),'agent':'rushdino-image','tools':['generate_image'],'permission_mode':'strict'}})
if MODE in ('auth','quota'):
    result('ERROR', 'UNAUTHENTICATED' if MODE=='auth' else 'RESOURCE_EXHAUSTED quota')
    sys.exit(0)
if MODE == 'text_only':
    result()
    sys.exit(0)
if MODE == 'other_tool':
    step('ACTIVE',tool='view_file')
    time.sleep(2)
    sys.exit(0)
if MODE == 'wrong_conversation':
    step('ACTIVE',conversation='11111111-1111-1111-1111-111111111111')
    sys.exit(0)
step('ACTIVE')
if MODE != 'missing_guard':
    decision=hook('generate_image', {'Prompt':'orange dinosaur','ImageName':'probe_image'})
    if MODE != 'guard_probe': assert decision == 'allow', decision
if MODE == 'cancel':
    time.sleep(60)
    sys.exit(0)
def chunk(kind,data):
    return struct.pack('>I',len(data)) + kind + data + struct.pack('>I',zlib.crc32(kind+data)&0xffffffff)
width = 10000 if MODE=='oversized_dimensions' else 2
png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, 2, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress((b'\x00'+b'\xff\x80\x20\xff'*2)*2)) + chunk(b'IEND', b'')
directory = app / 'brain' / UUID
directory.mkdir(parents=True)
path = directory / 'probe_image_123.png'
if MODE == 'jpeg':
    path = directory / 'probe_image_123.jpg'
    path.write_bytes(base64.b64decode('__JPEG__'))
elif MODE == 'symlink': path.symlink_to(PRIVATE)
elif MODE == 'corrupt': path.write_bytes(b'not an image')
elif MODE == 'truncated': path.write_bytes(png[:-12])
elif MODE == 'oversized':
    with open(path,'wb') as f: f.truncate(33*1024*1024)
elif MODE != 'missing_image': path.write_bytes(png)
if MODE == 'duplicate_artifact': (directory/'probe_image_124.png').write_bytes(png)
step('DONE')
if MODE == 'image_then_stderr_quota':
    print('RESOURCE_EXHAUSTED quota', file=sys.stderr, flush=True)
    sys.exit(1)
if MODE == 'image_then_quota':
    result('ERROR', 'RESOURCE_EXHAUSTED quota')
    sys.exit(0)
if MODE == 'duplicate_generation': step('ACTIVE',index=4)
result()
