import base64
import hashlib
import hmac
import http.client
import importlib
import json
import os
import re
import signal
import socket
import subprocess
import sys
import threading
import time
import urllib.request
import uuid
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "scripts"))
benchmark = importlib.import_module("benchmark")

P = Path(sys.argv[1])
P.mkdir(parents=True, exist_ok=True)
home = P / "home"
home.mkdir(exist_ok=True)


def port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


llmport, backendport, proxyport = port(), port(), port()
secret = "11" * 32


class LLM(benchmark.MockUpstreamHandler):
    def do_GET(self):
        if self.path.split("?")[0] == "/v1/models":
            data = {
                "models": [{"slug": "gpt-6.3-astra", "visibility": "list"}],
                "data": [
                    {
                        "id": "benchmark",
                        "name": "Benchmark Mock",
                        "context_length": 128000,
                        "architecture": {"output_modalities": ["text"]},
                    }
                ],
            }
            return self._reply(200, json.dumps(data).encode(), "application/json")
        return super().do_GET()

    def do_POST(self):
        if self.path.split("?")[0] != "/v1/chat/completions":
            return self._unhandled()
        req = json.loads(self._body())
        messages = req.get("messages", [])
        full = json.dumps(messages)
        matches = re.findall(r"rushdino://source/([a-f0-9]{64})", full)
        last_user = max(
            (i for i, m in enumerate(messages) if m.get("role") == "user"), default=-1
        )
        results = [m for m in messages[last_user + 1 :] if m.get("role") == "tool"]
        source = matches[-1] if matches else None
        (P / "llm-events.log").open("a").write(
            json.dumps(
                {"source": source, "tools": len(results), "results": results[-1:]}
            )
            + "\n"
        )
        content = json.dumps(results[-1]) if results else ""
        if source and not ("ALPHA-731" in content or "BETA-912" in content):
            name = "context_source"
            args = {"source_id": source}
        else:
            found = re.search(r"(ALPHA-731|BETA-912)", content)
            name = "send_user"
            args = {
                "text": "Result "
                + (found.group(1) if found else "NO-SOURCE")
                + "."
                + (" rushdino://source/" + source if source else ""),
                "final": True,
            }
        call = {
            "index": 0,
            "id": "call_fixture",
            "type": "function",
            "function": {"name": name, "arguments": json.dumps(args)},
        }
        chunks = [
            benchmark._sse_line(
                {
                    "id": "fixture",
                    "choices": [
                        {
                            "index": 0,
                            "delta": {"role": "assistant", "tool_calls": [call]},
                            "finish_reason": None,
                        }
                    ],
                }
            ),
            benchmark._sse_line(
                {
                    "id": "fixture",
                    "choices": [
                        {"index": 0, "delta": {}, "finish_reason": "tool_calls"}
                    ],
                }
            ),
            b"data: [DONE]\n\n",
        ]
        self._send_sse_chunked(chunks)


llm = benchmark.MockUpstream(P / "llm.log")
llm.RequestHandlerClass = LLM
# Reserve fixed ports while binding fixture listeners.
llmport = llm.server_address[1]
base = "http://127.0.0.1:%d/v1" % llmport
(home / "config.toml").write_text(
    f'''host = "127.0.0.1"\nport = {backendport}\nlog_level = "info"\ndata_dir = "{home}"\ndb_path = "{home}/data.db"\n[chat_model_choice]\nprofile_id = "benchmark"\nmodel = "benchmark"\n[[profiles]]\nid = "mock-openai"\nname = "Mock OpenAI"\nprovider_kind = "openai"\nauth_method = "oauth"\nbase_url = "{base}"\n[[profiles]]\nid = "benchmark"\nname = "benchmark"\nprovider_kind = "openrouter"\nauth_method = "apikey"\nbase_url = "{base}"\n[security]\ntls_mode = "proxy"\nallowed_origins = []\nallowed_external_hosts = []\ntrusted_proxies = []\n'''
)
(home / "credentials.toml").write_text(
    '[profiles.mock-openai]\naccess_token = "fixture-token"\ntoken_expires_at = 9223372036854775807\n[profiles.benchmark]\napi_key = "sk-qa-fixture"\n'
)
(home / "credentials.toml").chmod(0o600)
benchmark.seed_openrouter_catalog(home, base)
(P / "mode").write_text("online")
(P / "attachment.txt").write_text("ALPHA-731\n")


class Proxy(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def run_proxy(self):
        mode = (P / "mode").read_text().strip()
        if mode == "offline":
            self.close_connection = True
            return
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length) if length else None
        headers = {
            k: v
            for k, v in self.headers.items()
            if k.lower() not in ("host", "connection", "transfer-encoding")
        }
        c = http.client.HTTPConnection("127.0.0.1", backendport, timeout=120)
        try:
            c.request(self.command, self.path, body, headers)
            r = c.getresponse()
            if self.path.split("?")[0].startswith(("/api/runs", "/api/context")):
                (P / "proxy-events.log").open("a").write(
                    f"{self.command} {self.path.split(chr(63))[0]} {r.status} mode={mode}\n"
                )
            if (
                mode == "drop"
                and self.command == "POST"
                and self.path.split("?")[0] == "/api/runs"
                and r.status < 300
            ):
                r.read()
                (P / "mode").write_text("offline")
                (P / "proxy-events.log").open("a").write(
                    "dropped committed POST /api/runs status %s\n" % r.status
                )
                self.close_connection = True
                return
            self.send_response(r.status)
            for k, v in r.getheaders():
                if k.lower() not in (
                    "transfer-encoding",
                    "connection",
                    "content-length",
                ):
                    self.send_header(k, v)
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            while True:
                chunk = r.read1(16384)
                if not chunk:
                    break
                self.wfile.write(("%x\r\n" % len(chunk)).encode() + chunk + b"\r\n")
                self.wfile.flush()
            self.wfile.write(b"0\r\n\r\n")
            self.wfile.flush()
        except (OSError, ValueError, http.client.HTTPException):
            self.close_connection = True
        finally:
            c.close()

    do_GET = run_proxy
    do_POST = run_proxy
    do_PUT = run_proxy
    do_DELETE = run_proxy
    do_PATCH = run_proxy


proxy = ThreadingHTTPServer(("127.0.0.1", proxyport), Proxy)
proxy.daemon_threads = True
for server in [llm, proxy]:
    threading.Thread(target=server.serve_forever, daemon=True).start()
env = {
    "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
    "TMPDIR": str(P),
    "RUSHDINO_HOME": str(home),
    "RUSH_DINO_API_SECRET": secret,
    "RUSHDINO_ASSETS_BASE": f"http://127.0.0.1:{llmport}/assets",
    "RUST_LOG": "info",
}
server = subprocess.Popen(
    [str(ROOT / "target/debug/rushdino-server-it")],
    cwd=home,
    env=env,
    stdout=(P / "server.log").open("a"),
    stderr=subprocess.STDOUT,
)


def stop(_sig, _frame):
    raise SystemExit(0)


signal.signal(signal.SIGTERM, stop)
try:
    for _ in range(100):
        try:
            urllib.request.urlopen(
                f"http://127.0.0.1:{proxyport}/healthz", timeout=1
            ).close()
            break
        except OSError:
            time.sleep(0.1)
    else:
        raise RuntimeError("server did not start")
    body = json.dumps(
        {
            "name": "main",
            "profileId": "benchmark",
            "model": "benchmark",
            "create": False,
        }
    ).encode()
    ts = int(time.time())
    nonce = uuid.uuid4().hex
    canonical = f"{ts}:{nonce}:POST:/api/agents:{hashlib.sha256(body).hexdigest()}"
    signature = (
        base64.urlsafe_b64encode(
            hmac.new(bytes.fromhex(secret), canonical.encode(), hashlib.sha256).digest()
        )
        .rstrip(b"=")
        .decode()
    )
    request = urllib.request.Request(
        f"http://127.0.0.1:{proxyport}/api/agents",
        data=body,
        method="POST",
        headers={
            "Authorization": f"HMAC-SHA256 {ts}.{nonce}.{signature}",
            "Content-Type": "application/json",
        },
    )
    urllib.request.urlopen(request, timeout=15).close()
    (P / "ports").write_text(
        f"backend={backendport} proxy={proxyport} llm={llmport} server_pid={server.pid} fixture_pid={os.getpid()}\n"
    )
    while server.poll() is None:
        time.sleep(1)
finally:
    server.terminate()
    try:
        server.wait(timeout=10)
    except subprocess.TimeoutExpired:
        server.kill()
        server.wait()
