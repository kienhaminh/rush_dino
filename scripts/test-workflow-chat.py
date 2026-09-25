#!/usr/bin/env python3
"""Loopback workflow/chat contract check using a deterministic provider.

Build with `cargo build -p rushdino-server`, install Python `websockets`, then
run this script. It uses a temporary runtime home and never reads operator
credentials. It verifies the real HTTP/WS/tool/scheduler path, not live AI quality.
"""
import asyncio,base64,hashlib,hmac,json,os,pathlib,secrets,socket,subprocess,tempfile,threading,time,urllib.request
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
import websockets
requests_seen=[]
graph={'schemaVersion':2,'objective':'Draft a summary using the supplied launch details.','criteria':['The summary includes the supplied launch details.'],'maxConcurrency':2,'nodes':[{'id':'draft','capability':'agent','instructions':'Summarize these details: version 2 launches Friday.','dependsOn':[],'inputs':[],'outputs':['draft_text'],'timeoutSeconds':20,'maxAttempts':2},{'id':'review','capability':'agent','instructions':'Review the draft for accuracy.','dependsOn':['draft'],'inputs':['draft_text'],'outputs':['reviewed_text'],'timeoutSeconds':20,'maxAttempts':2}]}
class Provider(BaseHTTPRequestHandler):
 def log_message(self,*args):pass
 def do_POST(self):
  body=json.loads(self.rfile.read(int(self.headers['Content-Length'])));requests_seen.append(body)
  messages=body.get('messages',[]);last=messages[-1] if messages else {};tools=[];content='Chat remains responsive.'
  if not body.get('tools'):
   text=last.get('content','');data=json.loads(text) if text.startswith('{') else {}
   if 'Evaluate every success criterion' in data.get('instructions',''):
    content=json.dumps({'passed':True,'criteria':[{'criterion':c,'passed':True,'evidence':[{'nodeId':'review','quote':'Version 2 launches Friday.'}]} for c in data.get('criteria',[])],'summary':'Version 2 launches Friday.'})
   else:time.sleep(1);content='Version 2 launches Friday.'
  elif last.get('role')=='tool':
   try:value=json.loads(last.get('content',''))
   except Exception:value={}
   if value.get('reason')=='draft':tools=[{'id':'start-work','type':'function','function':{'name':'work','arguments':json.dumps({'action':'start','workId':value['workId'],'expectedVersion':value['workVersion']})}}];content=''
   elif value.get('workId'):content='Workflow started: rushdino://workflows/'+value['workId']
   else:content='Unexpected tool response: '+str(value)
  elif last.get('role')=='user' and 'Create a workflow' in str(last.get('content')):
   tools=[{'id':'create-work','type':'function','function':{'name':'work','arguments':json.dumps({'action':'create','graph':graph})}}];content=''
  msg={'role':'assistant','content':content}
  if tools:msg['tool_calls']=tools
  if body.get('stream'):
   delta=dict(msg)
   if tools:delta['tool_calls']=[dict(t,index=i) for i,t in enumerate(tools)]
   chunks=[{'id':'fixture','object':'chat.completion.chunk','choices':[{'index':0,'delta':delta,'finish_reason':None}]},{'id':'fixture','object':'chat.completion.chunk','choices':[{'index':0,'delta':{},'finish_reason':'tool_calls' if tools else 'stop'}],'usage':{'prompt_tokens':50,'completion_tokens':50,'total_tokens':100}}]
   data=(''.join('data: '+json.dumps(c)+'\n\n' for c in chunks)+'data: [DONE]\n\n').encode();kind='text/event-stream'
  else:data=json.dumps({'id':'fixture','object':'chat.completion','choices':[{'index':0,'message':msg,'finish_reason':'tool_calls' if tools else 'stop'}],'usage':{'prompt_tokens':50,'completion_tokens':50,'total_tokens':100}}).encode();kind='application/json'
  self.send_response(200);self.send_header('Content-Type',kind);self.send_header('Content-Length',str(len(data)));self.end_headers();self.wfile.write(data)
provider=ThreadingHTTPServer(('127.0.0.1',0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
home=pathlib.Path(tempfile.mkdtemp(prefix='rushdino-workflow-e2e-'));secret=secrets.token_bytes(32)
(home/'config.toml').write_text(f'''host = "127.0.0.1"
port = {port}
default_profile_id = "fixture"
[[profiles]]
id = "fixture"
name = "Fixture"
provider_kind = "ollama"
auth_method = "none"
default_model = "fixture-model"
base_url = "http://127.0.0.1:{provider.server_port}/v1"
[security]
hmac_auth_enabled = true
dashboard_auth_enabled = false
[gateway.telegram]
enabled = false
[gateway.discord]
enabled = false
[gateway.slack]
enabled = false
[gateway.mobile]
enabled = false
''');(home/'credentials.toml').write_text('api_secret = "'+secret.hex()+'"\n')
env={k:v for k,v in os.environ.items() if not k.startswith(('RUSHDINO_','RUSH_DINO_'))};env.update(RUSHDINO_HOME=str(home),RUSHDINO_BACKGROUND='1')
log=open(home/'server.log','wb');process=subprocess.Popen([str(pathlib.Path(__file__).resolve().parents[1]/'target/debug/rushdino-server')],env=env,stdout=log,stderr=log)
def auth(path,method='GET',body=b''):
 ts=str(int(time.time()));nonce=secrets.token_hex(16);canonical=':'.join([ts,nonce,method,path,hashlib.sha256(body).hexdigest()]);sig=base64.urlsafe_b64encode(hmac.new(secret,canonical.encode(),hashlib.sha256).digest()).decode().rstrip('=');return f'HMAC-SHA256 {ts}.{nonce}.{sig}'
def get(path):
 with urllib.request.urlopen(urllib.request.Request(f'http://127.0.0.1:{port}'+path,headers={'Authorization':auth(path)}),timeout=5) as res:return json.load(res)
async def check():
 async with websockets.connect(f'ws://127.0.0.1:{port}/api/ws/chat',additional_headers={'Authorization':auth('/api/ws/chat')},proxy=None) as ws:
  await ws.send(json.dumps({'type':'select_conversation','conversation_id':'desktop'}));await ws.send(json.dumps({'conversation_id':'desktop','message':'Create a workflow to draft and review the release summary.'}))
  work=None;frames=[]
  async with asyncio.timeout(30):
   async for raw in ws:
    event=json.loads(raw);frames.append(event)
    if event.get('type')=='error':raise RuntimeError(event)
    if event.get('type')=='tool_end' and event.get('tool_name')=='work':
     assert not event.get('is_error'),event
     value=json.loads(event['result']);work=value.get('workId',work)
    if event.get('type')=='assistant_message' and event.get('content','').startswith('Workflow started:'):break
  assert work,(frames,requests_seen)
  assert get('/api/workflows/'+work)['state']=='executing', 'workflow must still be running during foreground chat'
  await ws.send(json.dumps({'conversation_id':'desktop','message':'ping'}))
  responsive=False
  async with asyncio.timeout(20):
   async for raw in ws:
    event=json.loads(raw)
    if event.get('type')=='assistant_message' and event.get('content')=='Chat remains responsive.':responsive=True;break
  assert responsive
 for _ in range(100):
  detail=get('/api/workflows/'+work)
  if detail['state'] in ('completed','failed','unknown'):break
  await asyncio.sleep(.1)
 assert detail['state']=='completed',detail
 for _ in range(30):
  history=get('/api/conversations/desktop')['messages'];finals=[m for m in history if m['content'].startswith('[Workflow:')]
  if finals:break
  await asyncio.sleep(.1)
 assert len(finals)==1,finals
 assert not get('/api/conversations/mobile')['messages']
 assert len(detail['attempts'])==3,detail
 result={'status':'passed','workId':work,'state':detail['state'],'attempts':len(detail['attempts']),'chat_responsive':responsive,'source_isolation':True,'one_persisted_result':True,'provider_requests':len(requests_seen),'runtime_home':str(home)}
 (home/'result.json').write_text(json.dumps(result,indent=2));print(json.dumps(result))
try:
 for _ in range(100):
  if process.poll() is not None:raise RuntimeError('backend exited: '+str(home/'server.log'))
  try:get('/healthz');break
  except Exception:time.sleep(.1)
 else:raise TimeoutError('health: '+str(home/'server.log'))
 asyncio.run(check())
finally:
 process.terminate()
 try:process.wait(timeout=5)
 except subprocess.TimeoutExpired:process.kill();process.wait()
 provider.shutdown();log.close()
