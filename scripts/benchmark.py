#!/usr/bin/env python3
"""Performance snapshot of the shipped RushDino server.

Builds the release rushdino binary (or uses `--binary` / `--skip-build`), runs
`rushdino start --foreground` on disposable RUSHDINO_HOMEs against a local
OpenRouter-compatible streaming mock LLM, and writes
dist/benchmarks/<UTC>-<commit>/ with results.json, REPORT.md, server.log and
upstream.log.

    python3 scripts/benchmark.py [--quick | --mode {full,quick}]
        [--binary <path> | --skip-build] [--compare <results.json>]
"""

import argparse
import atexit
import base64
import datetime
import gzip
import hashlib
import hmac
import http.client
import json
import math
import multiprocessing
import os
import platform
import re
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SECRET = "rushdino-benchmark-secret"
CHAT_MODEL = {"profile_id": "benchmark", "model": "benchmark"}
ASSETS = ROOT / "crates" / "common" / "src"
SPAWNED = []
CHAT_INTERVAL = 0.55

MODE_DEFAULTS = {
    "full": {
        "boots": 5,
        "requests": 300,
        "chat_turns": 30,
        "react_turns": 5,
        "concurrency": [1, 8, 32],
        "load_seconds": 3.0,
        "load_rounds": 3,
        "idle": 10.0,
        "settle": 3.0,
        "stream_chunks": 64,
        "stream_chunk_delay_ms": 1.0,
        "seeded_requests": 100,
        "seed_messages": 5000,
        "seed_agent_messages": 2500,
        "seed_runs": 1000,
        "seed_spans": 2500,
    },
    "quick": {
        "boots": 1,
        "requests": 30,
        "chat_turns": 5,
        "react_turns": 2,
        "concurrency": [1, 8],
        "load_seconds": 1.0,
        "load_rounds": 1,
        "idle": 1.0,
        "settle": 0.5,
        "stream_chunks": 50,
        "stream_chunk_delay_ms": 0.5,
        "seeded_requests": 20,
        "seed_messages": 500,
        "seed_agent_messages": 250,
        "seed_runs": 150,
        "seed_spans": 300,
    },
}

SEEDED_POLL_ENDPOINTS = (
    ("agents", "/api/agents"),
    ("attention", "/api/attention"),
    ("team_activity", "/api/team-activity"),
    ("metrics", "/api/metrics"),
    ("system_summary", "/api/system/summary"),
)

GZIP_CHECK_ENDPOINTS = (
    "/api/agents",
    "/api/attention",
    "/api/team-activity",
    "/api/metrics",
    "/api/system/summary",
)


def run(cmd, **kwargs):
    return subprocess.run(cmd, check=True, capture_output=True, text=True, cwd=ROOT, **kwargs).stdout.strip()


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def percentile(values, p):
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(0, math.ceil(p / 100 * len(ordered)) - 1)]


def stats(values):
    if not values:
        return {}
    return {
        "n": len(values),
        "min": round(min(values), 3),
        "p50": round(percentile(values, 50), 3),
        "p95": round(percentile(values, 95), 3),
        "p99": round(percentile(values, 99), 3),
        "max": round(max(values), 3),
        "mean": round(sum(values) / len(values), 3),
    }


def histogram(codes):
    counts = {}
    for code in codes:
        counts[str(code)] = counts.get(str(code), 0) + 1
    return counts


def environment():
    commit = run(["git", "rev-parse", "HEAD"])
    dirty = bool(run(["git", "status", "--porcelain", "--untracked-files=no"]))
    env = {
        "commit": commit,
        "dirty": dirty,
        "rustc": run(["rustc", "-V"]),
        "python": platform.python_version(),
        "os": platform.platform(),
        "cpu_count": os.cpu_count(),
        "load_average_start": [round(x, 2) for x in os.getloadavg()],
    }
    if sys.platform == "darwin":
        env["os"] = "macOS " + run(["sw_vers", "-productVersion"])
        env["cpu"] = run(["sysctl", "-n", "machdep.cpu.brand_string"])
        env["memory_gb"] = round(int(run(["sysctl", "-n", "hw.memsize"])) / 2**30, 1)
    return env


class MockUpstream(ThreadingHTTPServer):
    """Local OpenRouter-compatible streaming mock LLM and asset server."""

    daemon_threads = True

    def __init__(self, log_path, stream_chunks=64, stream_chunk_delay_ms=1.0):
        super().__init__(("127.0.0.1", 0), MockUpstreamHandler)
        self.lock = threading.Lock()
        self.calls = 0
        self.tool_call_rounds = 0
        self.chunks_emitted = 0
        self.assets = 0
        self.unhandled = []
        self.stream_chunks = max(1, int(stream_chunks))
        self.stream_chunk_delay_s = max(0.0, float(stream_chunk_delay_ms)) / 1000.0
        self.fixture_path = None
        self.log = open(log_path, "a", buffering=1)

    @property
    def base_url(self):
        return "http://127.0.0.1:%d" % self.server_address[1]


def _sse_line(payload):
    return ("data: %s\n\n" % json.dumps(payload)).encode("utf-8")


def _extract_last_turn_state(request_json):
    """Return (last_user_text, tool_results_since_last_user) from chat messages."""
    messages = request_json.get("messages") or []
    last_user_idx = -1
    last_user_text = ""
    for idx, msg in enumerate(messages):
        if msg.get("role") == "user":
            last_user_idx = idx
            content = msg.get("content", "")
            last_user_text = content if isinstance(content, str) else json.dumps(content)
    tool_count = sum(1 for msg in messages[last_user_idx + 1 :] if msg.get("role") == "tool")
    return last_user_text, tool_count


class MockUpstreamHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        self.server.log.write("%s %s\n" % (datetime.datetime.now(datetime.timezone.utc).isoformat(), fmt % args))

    def _body(self):
        length = int(self.headers.get("content-length") or 0)
        return self.rfile.read(length) if length else b""

    def _reply(self, status, body, content_type):
        self.send_response(status)
        self.send_header("content-type", content_type)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _send_sse_chunked(self, parts):
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.send_header("transfer-encoding", "chunked")
        self.end_headers()
        for part in parts:
            if not part:
                continue
            self.wfile.write(("%x\r\n" % len(part)).encode("ascii"))
            self.wfile.write(part)
            self.wfile.write(b"\r\n")
            self.wfile.flush()
        self.wfile.write(b"0\r\n\r\n")
        self.wfile.flush()

    def _unhandled(self):
        self._body()
        with self.server.lock:
            self.server.unhandled.append("%s %s" % (self.command, self.path))
        self._reply(404, b"{}", "application/json")

    def do_GET(self):
        path = self.path.split("?")[0]
        if path == "/v1/models":
            catalog = {
                "data": [
                    {
                        "id": "benchmark",
                        "name": "Benchmark Mock",
                        "context_length": 128000,
                        "architecture": {"output_modalities": ["text"]},
                    }
                ]
            }
            return self._reply(200, json.dumps(catalog).encode("utf-8"), "application/json")
        source = ASSETS / path[len("/assets/") :] if path.startswith("/assets/") else None
        if source is None or ".." in path or not source.is_file():
            return self._unhandled()
        with self.server.lock:
            self.server.assets += 1
        self._reply(200, source.read_bytes(), "application/octet-stream")

    def _stream_tool_calls(self, fixture_path):
        tool_calls = [
            {
                "index": idx,
                "id": "call_bench_%d" % idx,
                "type": "function",
                "function": {
                    "name": "read",
                    "arguments": json.dumps({"path": str(fixture_path), "offset": idx * 75, "limit": 75}),
                },
            }
            for idx in range(4)
        ]
        yield _sse_line({"id": "chatcmpl-bench", "choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": tool_calls}, "finish_reason": None}]})
        yield _sse_line({"id": "chatcmpl-bench", "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]})
        yield _sse_line({"id": "chatcmpl-bench", "choices": [], "usage": {"prompt_tokens": 120, "completion_tokens": 48, "total_tokens": 168}})
        yield b"data: [DONE]\n\n"

    def _stream_text_chunks(self, n_chunks, delay_s):
        for i in range(n_chunks):
            if i > 0 and delay_s > 0:
                time.sleep(delay_s)
            yield _sse_line(
                {
                    "id": "chatcmpl-bench",
                    "object": "chat.completion.chunk",
                    "choices": [{"index": 0, "delta": {"content": "chunk-%03d " % i}, "finish_reason": None}],
                }
            )
        yield _sse_line(
            {
                "id": "chatcmpl-bench",
                "object": "chat.completion.chunk",
                "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
            }
        )
        yield _sse_line(
            {
                "id": "chatcmpl-bench",
                "object": "chat.completion.chunk",
                "choices": [],
                "usage": {"prompt_tokens": 40, "completion_tokens": n_chunks, "total_tokens": 40 + n_chunks},
            }
        )
        yield b"data: [DONE]\n\n"

    def do_POST(self):
        if self.path.split("?")[0] != "/v1/chat/completions":
            return self._unhandled()
        raw = self._body()
        req = json.loads(raw) if raw else {}
        last_user_text, tool_count = _extract_last_turn_state(req)
        wants_tools = "[multi-tool]" in last_user_text and tool_count == 0 and self.server.fixture_path is not None

        with self.server.lock:
            self.server.calls += 1
            if wants_tools:
                self.server.tool_call_rounds += 1
            else:
                self.server.chunks_emitted += self.server.stream_chunks

        if req.get("stream", True) is False and not wants_tools:
            content = "".join("chunk-%03d " % i for i in range(self.server.stream_chunks))
            payload = {
                "id": "chatcmpl-bench",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 40, "completion_tokens": self.server.stream_chunks, "total_tokens": 40 + self.server.stream_chunks},
            }
            return self._reply(200, json.dumps(payload).encode("utf-8"), "application/json")

        if wants_tools:
            self._send_sse_chunked(self._stream_tool_calls(self.server.fixture_path))
        else:
            self._send_sse_chunked(self._stream_text_chunks(self.server.stream_chunks, self.server.stream_chunk_delay_s))


def seed_openrouter_catalog(home, base_url):
    """Write a fresh OpenRouter disk catalog snapshot for the loopback mock."""
    catalog_dir = home / "model-catalogs"
    catalog_dir.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256(base_url.encode("utf-8")).hexdigest()
    snapshot = {
        "base_url": base_url,
        "synced_at": int(time.time()),
        "models": [
            {
                "id": "benchmark",
                "name": "Benchmark Mock",
                "description": "Local mock streaming model",
                "context_window": 128000,
                "is_reasoning": False,
            }
        ],
        "discovery_initialized": True,
        "free_history": {},
    }
    (catalog_dir / ("openrouter-%s.json" % digest)).write_text(json.dumps(snapshot, indent=2) + "\n")


def write_react_fixture(home):
    """Create a ~25 KB text fixture containing credential literals to exercise SecretRedactor."""
    fixture = home / "bench_fixture.txt"
    lines = []
    for i in range(300):
        secret_note = f" token={SECRET} api_key=sk-benchmark" if i % 30 == 0 else ""
        lines.append(f"line-{i:04d}: RushDino benchmark payload record alpha beta gamma delta epsilon{secret_note}\n")
    fixture.write_text("".join(lines))
    return fixture


def make_home(parent, port, llm_base):
    home = Path(tempfile.mkdtemp(prefix="home-", dir=parent))
    assert str(home).startswith(str(parent)), home
    base_url = f"{llm_base}/v1"
    (home / "config.toml").write_text(
        f'''host = "127.0.0.1"
port = {port}
log_level = "info"
data_dir = "{home}"
db_path = "{home / 'data.db'}"

[chat_model_choice]
profile_id = "benchmark"
model = "benchmark"

[[profiles]]
id = "benchmark"
name = "benchmark"
provider_kind = "openrouter"
auth_method = "apikey"
base_url = "{base_url}"

[security]
tls_mode = "proxy"
allowed_origins = ["http://127.0.0.1:{port}"]
allowed_external_hosts = []
trusted_proxies = []
'''
    )
    credentials = home / "credentials.toml"
    credentials.write_text(f'api_secret = "{SECRET}"\n\n[profiles.benchmark]\napi_key = "sk-benchmark"\n')
    credentials.chmod(0o600)
    seed_openrouter_catalog(home, base_url)
    write_react_fixture(home)
    return home


def signature(method, path, body):
    ts = int(time.time())
    nonce = uuid.uuid4().hex
    message = "%d:%s:%s:%s:%s" % (ts, nonce, method, path.split("?")[0], hashlib.sha256(body).hexdigest())
    mac = hmac.new(SECRET.encode(), message.encode(), hashlib.sha256).digest()
    return "HMAC-SHA256 %d.%s.%s" % (ts, nonce, base64.urlsafe_b64encode(mac).rstrip(b"=").decode())


class Client:
    def __init__(self, port):
        self.port = port
        self.conn = None

    def request(self, method, path, payload=None, signed=True, extra_headers=None):
        body = json.dumps(payload).encode() if payload is not None else b""
        headers = {"content-type": "application/json"} if payload is not None else {}
        if signed:
            headers["authorization"] = signature(method, path, body)
        if extra_headers:
            headers.update(extra_headers)
        for attempt in (0, 1):
            if self.conn is None:
                self.conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
            try:
                start = time.perf_counter()
                self.conn.request(method, path, body=body or None, headers=headers)
                response = self.conn.getresponse()
                data = response.read()
                elapsed = (time.perf_counter() - start) * 1000
                self._last_headers = {k.lower(): v for k, v in response.getheaders()}
                return response.status, data, elapsed
            except (ConnectionError, http.client.HTTPException, OSError):
                if self.conn is not None:
                    self.conn.close()
                self.conn = None
                if attempt:
                    raise
        raise AssertionError("unreachable")

    def request_with_headers(self, method, path, payload=None, signed=True, extra_headers=None):
        status, data, elapsed = self.request(method, path, payload=payload, signed=signed, extra_headers=extra_headers)
        return status, data, elapsed, getattr(self, "_last_headers", {})


class Server:
    def __init__(self, binary, home, port, log, upstream):
        self.binary, self.home, self.port, self.log = binary, home, port, log
        self.assets_base = upstream.base_url + "/assets"
        self.proc = None

    def start(self, label):
        self.log.write("\n===== %s =====\n" % label)
        self.log.flush()
        env = {k: v for k, v in os.environ.items() if not k.startswith("RUSHDINO_")}
        env.update(RUSHDINO_HOME=str(self.home), RUSHDINO_ASSETS_BASE=self.assets_base, RUST_LOG="info")
        start = time.perf_counter()
        self.proc = subprocess.Popen(
            [str(self.binary), "start", "--foreground"], env=env, cwd=self.home, stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True
        )
        SPAWNED.append(self.proc)
        deadline = start + 60
        while time.perf_counter() < deadline:
            if self.proc.poll() is not None:
                raise SystemExit("server exited during boot (code %s); see server.log" % self.proc.returncode)
            try:
                conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=1)
                conn.request("GET", "/healthz")
                if conn.getresponse().status == 200:
                    conn.close()
                    return (time.perf_counter() - start) * 1000
                conn.close()
            except OSError:
                pass
            time.sleep(0.005)
        raise SystemExit("server not ready within 60 s; see server.log")

    def ps(self, field):
        return run(["ps", "-o", field + "=", "-p", str(self.proc.pid)])

    def rss_kb(self):
        return int(self.ps("rss"))

    def footprint_bytes(self):
        if sys.platform != "darwin":
            return None
        out = run(["footprint", "-f", "bytes", str(self.proc.pid)])
        match = re.search(r"Footprint:\s+([\d,]+)\s+B(?:\s|$)", out)
        if match is None:
            raise SystemExit("footprint returned no byte total for server %d" % self.proc.pid)
        return int(match.group(1).replace(",", ""))

    def cpu_seconds(self):
        value = self.ps("time")
        days, _, clock = value.rpartition("-")
        seconds = 0.0
        for part in clock.split(":"):
            seconds = seconds * 60 + float(part)
        return seconds + (int(days) * 86400 if days else 0)

    def stop(self):
        start = time.perf_counter()
        terminate(self.proc)
        return (time.perf_counter() - start) * 1000


def terminate(proc):
    if proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
        proc.wait(timeout=15)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, signal.SIGKILL)
        proc.wait()
    except ProcessLookupError:
        pass


def cleanup(*_):
    for proc in SPAWNED:
        terminate(proc)


def wait_for_asset_sync(upstream, quiet=2.0, limit=60.0):
    deadline = time.perf_counter() + limit
    seen, since = upstream.assets, time.perf_counter()
    while time.perf_counter() < deadline:
        time.sleep(0.2)
        if upstream.assets != seen:
            seen, since = upstream.assets, time.perf_counter()
        elif time.perf_counter() - since >= quiet:
            return
    raise SystemExit("bundled-asset sync still downloading after %d s" % limit)


def load_worker(args):
    port, path, seconds = args
    client = Client(port)
    latencies, codes = [], []
    deadline = time.perf_counter() + seconds
    while time.perf_counter() < deadline:
        status, _, ms = client.request("GET", path, signed=False)
        codes.append(status)
        if status == 200:
            latencies.append(ms)
    return latencies, codes


class RssSampler(threading.Thread):
    def __init__(self, server):
        super().__init__(daemon=True)
        self.server, self.peak, self.running = server, 0, True

    def run(self):
        while self.running:
            try:
                self.peak = max(self.peak, self.server.rss_kb())
            except subprocess.CalledProcessError:
                return
            time.sleep(0.1)

    def finish(self):
        self.running = False
        self.join()
        return self.peak


def boot_series(binary, parent, llm, log, runs, warm):
    ready, rss, stop = [], [], []
    port = free_port()
    home = make_home(parent, port, llm.base_url)
    if warm:
        server = Server(binary, home, port, log, llm)
        server.start("warm-boot prime")
        server.stop()
    for i in range(runs):
        if not warm and i:
            port = free_port()
            home = make_home(parent, port, llm.base_url)
        server = Server(binary, home, port, log, llm)
        ready.append(server.start("%s boot %d" % ("warm" if warm else "cold", i + 1)))
        time.sleep(0.2)
        rss.append(server.rss_kb())
        stop.append(server.stop())
        if not warm:
            shutil.rmtree(home)
    return {"ready_ms": stats(ready), "rss_kb_at_ready": stats(rss), "stop_ms": stats(stop), "samples": {"ready_ms": ready}}


def fetch_run_ttft_ms(client, run_id):
    """Read server-recorded TTFT (ms) from GET /api/runs/:id -> GET /api/traces/:trace_id."""
    if not run_id:
        return None
    status, data, _ = client.request("GET", f"/api/runs/{run_id}")
    if status != 200:
        return None
    trace_id = (json.loads(data).get("snapshot") or {}).get("traceId")
    if not trace_id:
        return None
    status, data, _ = client.request("GET", f"/api/traces/{trace_id}")
    if status != 200:
        return None
    ttfts = []
    for span in json.loads(data).get("spans") or []:
        if span.get("kind") == "llm_call":
            val = (span.get("attributes") or {}).get("ttftMs")
            if isinstance(val, (int, float)):
                ttfts.append(float(val))
    return ttfts[-1] if ttfts else None


def measure_chat_batch(client, llm, count, message_fn, rate_limit_state):
    """Run `count` chat turns and collect turn latency, TTFT, and LLM call counts."""
    calls_before = llm.calls
    samples, ttfts, statuses = [], [], []
    for i in range(count):
        time.sleep(max(0.0, rate_limit_state[0] + CHAT_INTERVAL - time.perf_counter()))
        rate_limit_state[0] = time.perf_counter()
        status, data, ms = client.request("POST", "/api/chat", {"message": message_fn(i), **CHAT_MODEL})
        reply = json.loads(data) if status == 200 else {}
        statuses.append(reply.get("status", status))
        if status != 200 or reply.get("status") != "completed":
            raise SystemExit("chat turn %d returned %d: %s" % (i, status, data[:300]))
        samples.append(ms)
        ttft = fetch_run_ttft_ms(client, reply.get("run_id"))
        if ttft is not None:
            ttfts.append(ttft)
    return {
        "turns": count,
        "ms": stats(samples),
        "ttft_ms": stats(ttfts),
        "llm_calls_per_turn": round((llm.calls - calls_before) / count, 2) if count else 0.0,
        "status": histogram(statuses),
        "samples_ms": samples,
        "ttft_samples_ms": ttfts,
    }


def steady_state(binary, parent, llm, log, params):
    port = free_port()
    home = make_home(parent, port, llm.base_url)
    llm.fixture_path = home / "bench_fixture.txt"
    server = Server(binary, home, port, log, llm)
    server.start("steady state")
    client = Client(port)
    result = {}
    last_chat = [0.0]

    def chat(message):
        time.sleep(max(0.0, last_chat[0] + CHAT_INTERVAL - time.perf_counter()))
        last_chat[0] = time.perf_counter()
        return client.request("POST", "/api/chat", {"message": message, **CHAT_MODEL})

    for _ in range(3):
        status, data, _ = chat("warm up")
        if status != 200:
            raise SystemExit("warm-up chat returned %d: %s" % (status, data[:300]))
    wait_for_asset_sync(llm)
    time.sleep(params.settle)

    rss0, cpu0 = server.rss_kb(), server.cpu_seconds()
    time.sleep(params.idle)
    result["idle"] = {
        "seconds": params.idle,
        "cpu_percent": round((server.cpu_seconds() - cpu0) / params.idle * 100, 3),
        "rss_kb_start": rss0,
        "rss_kb_end": server.rss_kb(),
        "footprint_bytes": server.footprint_bytes(),
    }

    result["latency"] = {}
    for name, path, signed in (("healthz", "/healthz", False), ("sessions", "/api/sessions", True)):
        samples, codes = [], []
        for _ in range(params.requests):
            status, _, ms = client.request("GET", path, signed=signed)
            codes.append(status)
            if status == 200:
                samples.append(ms)
        if len(samples) != params.requests:
            raise SystemExit("GET %s returned %s" % (path, histogram(codes)))
        result["latency"][name] = {"ms": stats(samples), "status": histogram(codes), "samples_ms": samples}

    result["chat"] = measure_chat_batch(
        client, llm, params.chat_turns, lambda i: "benchmark turn %d" % i, last_chat
    )
    if params.react_turns > 0:
        result["react"] = measure_chat_batch(
            client, llm, params.react_turns, lambda i: "[multi-tool] inspect fixture turn %d" % i, last_chat
        )

    time.sleep(params.settle)
    result["memory"] = {
        "rss_kb_after_chat": server.rss_kb(),
        "footprint_bytes_after_chat": server.footprint_bytes(),
    }

    result["throughput"] = []
    with multiprocessing.Pool(max(params.concurrency)) as pool:
        sampler = RssSampler(server)
        sampler.start()
        try:
            for clients in params.concurrency:
                rounds, latencies, codes = [], [], []
                for _ in range(params.load_rounds):
                    chunks = pool.map(load_worker, [(port, "/healthz", params.load_seconds)] * clients)
                    done = [ms for chunk, _ in chunks for ms in chunk]
                    rounds.append(round(len(done) / params.load_seconds, 1))
                    latencies += done
                    codes += [code for _, chunk in chunks for code in chunk]
                result["throughput"].append(
                    {
                        "clients": clients,
                        "seconds_per_round": params.load_seconds,
                        "rounds_requests_per_second": rounds,
                        "requests_per_second": percentile(rounds, 50),
                        "ms": stats(latencies),
                        "status": histogram(codes),
                    }
                )
        finally:
            result["memory"]["peak_rss_kb_under_load"] = sampler.finish()

    time.sleep(params.settle)
    result["memory"]["rss_kb_after_load"] = server.rss_kb()
    result["memory"]["footprint_bytes_after_load"] = server.footprint_bytes()
    result["stop_ms"] = round(server.stop(), 3)
    return result


def seed_database(db_path, counts):
    """Populate realistic rows into messages, agent_messages, runtime_runs, and trace_spans."""
    now = datetime.datetime.now(datetime.timezone.utc)
    bots = ["main", "analyst", "reviewer", "researcher", "builder", "verifier", "planner", "ops"]
    conn = sqlite3.connect(str(db_path))
    try:
        cur = conn.cursor()
        cur.execute("PRAGMA journal_mode=WAL")
        cur.execute("PRAGMA synchronous=NORMAL")

        def ts_ago(seconds):
            return (now - datetime.timedelta(seconds=seconds)).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"

        # Seed peer bots so /api/agents returns a realistic team.
        bot_rows = [
            (
                bot_id,
                bot_id.title(),
                f"Benchmark specialist bot ({bot_id})",
                f"You are {bot_id}, a specialist assistant.",
                ts_ago(86400),
                ts_ago(300),
            )
            for bot_id in bots[1:]
        ]
        cur.executemany(
            "INSERT OR IGNORE INTO bots (id, display_name, description, system_prompt, created_at, updated_at) "
            "VALUES (?, ?, ?, ?, ?, ?)",
            bot_rows,
        )

        # Seed extra user conversations for realistic history spread.
        conv_ids = ["desktop"] + [f"bench-conv-{i:02d}" for i in range(1, 21)]
        conv_rows = [
            (cid, f"Benchmark Thread {idx}", "user", "local", "session", ts_ago(86400 * 7), ts_ago(idx * 120))
            for idx, cid in enumerate(conv_ids[1:], start=1)
        ]
        cur.executemany(
            "INSERT OR IGNORE INTO conversations (id, title, kind, owner_id, source, created_at, updated_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            conv_rows,
        )

        # Seed messages.
        n_msg = counts["messages"]
        msg_rows = [
            (
                f"seed-msg-{i:06d}",
                conv_ids[i % len(conv_ids)],
                "user" if i % 2 == 0 else "assistant",
                f"Seeded conversation message {i}: analyzing query latencies, index selectivity, and streaming throughput.",
                ts_ago((n_msg - i) * 10),
            )
            for i in range(n_msg)
        ]
        cur.executemany(
            "INSERT INTO messages (id, conversation_id, role, content, created_at) VALUES (?, ?, ?, ?, ?)",
            msg_rows,
        )

        # Seed agent_messages (cap active/attention rows at realistic levels while scaling total rows).
        n_amsg = counts["agent_messages"]
        amsg_rows = []
        for i in range(n_amsg):
            if i < 12:
                state, kind = "pending", ("blocker" if i % 3 == 0 else "review_request")
            elif i < 20:
                state, kind = "processing", "request"
            else:
                state = "failed" if i % 50 == 0 else "processed"
                kind = "response" if i % 2 else "request"
            from_a = bots[i % len(bots)]
            to_a = bots[(i + 1) % len(bots)]
            amsg_rows.append(
                (
                    f"seed-amsg-{i:06d}",
                    from_a,
                    to_a,
                    f"Inter-agent handoff {i} from {from_a} to {to_a}: verify index plan and report metrics.",
                    1 if state == "processed" else 0,
                    state,
                    kind,
                    ts_ago((n_amsg - i) * 15),
                )
            )
        cur.executemany(
            "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, kind, created_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            amsg_rows,
        )

        # Seed runtime_runs + trace_spans + usage_metrics.
        n_runs = counts["runtime_runs"]
        run_rows = []
        usage_rows = []
        for i in range(n_runs):
            if i < 3:
                state = "running"
            elif i % 40 == 0:
                state = "failed"
            else:
                state = "completed"
            created = ts_ago((n_runs - i) * 60)
            completed = ts_ago(max(0, (n_runs - i) * 60 - 2)) if state in ("completed", "failed") else None
            cid = conv_ids[i % len(conv_ids)]
            trace_id = f"seed-trace-{i:06d}"
            run_rows.append(
                (
                    f"seed-run-{i:06d}",
                    "assistant",
                    state,
                    f"seed-sess-{i:06d}",
                    cid,
                    f"Benchmark Run {i}",
                    "openrouter",
                    "benchmark",
                    trace_id,
                    created,
                    created,
                    completed,
                    completed or created,
                )
            )
            usage_rows.append(
                (
                    f"seed-usage-{i:06d}",
                    cid,
                    "openrouter",
                    "benchmark",
                    "apikey",
                    1200 + (i % 500),
                    320 + (i % 200),
                    1520 + (i % 700),
                    15 + (i % 25),
                    85 + (i % 120),
                    created,
                )
            )
        cur.executemany(
            "INSERT INTO runtime_runs "
            "(id, kind, state, session_id, conversation_id, title, provider, model, trace_id, "
            "created_at, started_at, completed_at, updated_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            run_rows,
        )
        cur.executemany(
            "INSERT INTO usage_metrics "
            "(id, conversation_id, provider, model, auth_method, prompt_tokens, completion_tokens, "
            "total_tokens, ttft_ms, total_ms, created_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            usage_rows,
        )

        n_spans = counts["trace_spans"]
        span_rows = []
        for i in range(n_spans):
            run_idx = i % max(1, n_runs)
            is_root = i < n_runs
            trace_id = f"seed-trace-{run_idx:06d}"
            parent_id = None if is_root else f"seed-span-{run_idx:06d}"
            kind = "request" if is_root else ("llm_call" if i % 2 == 0 else "tool_call")
            started = ts_ago((n_spans - i) * 20)
            attrs = json.dumps({"ttftMs": 12 + (i % 20)}) if kind == "llm_call" else None
            span_rows.append(
                (
                    f"seed-span-{i:06d}",
                    trace_id,
                    parent_id,
                    kind,
                    f"bench.{kind}",
                    "ok",
                    conv_ids[run_idx % len(conv_ids)],
                    bots[i % len(bots)],
                    attrs,
                    "openrouter" if kind != "tool_call" else None,
                    "benchmark" if kind != "tool_call" else None,
                    1200 if kind == "llm_call" else None,
                    160 if kind == "llm_call" else None,
                    45 + (i % 80),
                    started,
                    started,
                    started,
                )
            )
        cur.executemany(
            "INSERT INTO trace_spans "
            "(span_id, trace_id, parent_span_id, kind, name, status, conversation_id, agent_id, "
            "attributes_json, provider, model, prompt_tokens, completion_tokens, duration_ms, "
            "started_at, ended_at, created_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            span_rows,
        )
        conn.commit()
        cur.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    finally:
        conn.close()


def check_gzip_compression(client):
    """Send Accept-Encoding: gzip on JSON endpoints and measure wire vs decoded sizes."""
    checks = []
    for path in GZIP_CHECK_ENDPOINTS:
        status, raw, ms, headers = client.request_with_headers(
            "GET", path, signed=True, extra_headers={"Accept-Encoding": "gzip"}
        )
        encoding = headers.get("content-encoding", "").lower()
        wire_bytes = len(raw)
        if encoding == "gzip":
            decoded = gzip.decompress(raw)
            decoded_bytes = len(decoded)
        else:
            decoded = raw
            decoded_bytes = wire_bytes
        if status != 200:
            raise SystemExit("gzip check GET %s returned %d" % (path, status))
        json.loads(decoded)
        ratio = round(wire_bytes / decoded_bytes, 3) if decoded_bytes else 1.0
        checks.append(
            {
                "path": path,
                "status": status,
                "content_encoding": encoding or "identity",
                "compressed": encoding == "gzip",
                "wire_bytes": wire_bytes,
                "decoded_bytes": decoded_bytes,
                "ratio": ratio,
                "ms": round(ms, 3),
            }
        )
    ratios = [row["ratio"] for row in checks if row["compressed"]]
    return {
        "endpoints": checks,
        "compressed_count": sum(1 for row in checks if row["compressed"]),
        "total_count": len(checks),
        "avg_ratio": round(sum(ratios) / len(ratios), 3) if ratios else 1.0,
    }


def seeded_db_benchmark(binary, parent, llm, log, params):
    """Initialize a fresh DB via server migrations, seed rows via sqlite3, and time polling + gzip."""
    port = free_port()
    home = make_home(parent, port, llm.base_url)
    server = Server(binary, home, port, log, llm)
    server.start("seeded-db migrate")
    server.stop()

    counts = {
        "messages": params.seed_messages,
        "agent_messages": params.seed_agent_messages,
        "runtime_runs": params.seed_runs,
        "trace_spans": params.seed_spans,
    }
    seed_start = time.perf_counter()
    seed_database(home / "data.db", counts)
    seed_ms = round((time.perf_counter() - seed_start) * 1000, 3)

    server = Server(binary, home, port, log, llm)
    boot_ms = round(server.start("seeded-db serve"), 3)
    client = Client(port)
    endpoints = {}
    try:
        for name, path in SEEDED_POLL_ENDPOINTS:
            samples, codes = [], []
            payload_bytes = 0
            for _ in range(params.seeded_requests):
                status, data, ms = client.request("GET", path, signed=True)
                codes.append(status)
                if status == 200:
                    samples.append(ms)
                    payload_bytes = len(data)
            if len(samples) != params.seeded_requests:
                raise SystemExit("seeded GET %s returned %s" % (path, histogram(codes)))
            endpoints[name] = {
                "path": path,
                "first_ms": round(samples[0], 3),
                "ms": stats(samples),
                "payload_bytes": payload_bytes,
                "status": histogram(codes),
                "samples_ms": samples,
            }
        gzip_result = check_gzip_compression(client)
    finally:
        stop_ms = round(server.stop(), 3)
        shutil.rmtree(home, ignore_errors=True)

    return {
        "counts": counts,
        "seed_ms": seed_ms,
        "boot_ms": boot_ms,
        "stop_ms": stop_ms,
        "requests_per_endpoint": params.seeded_requests,
        "endpoints": endpoints,
        "gzip": gzip_result,
    }


def bytes_to_mb(size):
    return None if size is None else size / 2**20


def summarize(results):
    st = results["steady"]
    s = {
        "server_binary_mb": round(results["binaries"]["rushdino"] / 2**20, 2),
        "cold_boot_p50_ms": results["boot"]["cold"]["ready_ms"]["p50"],
        "warm_boot_p50_ms": results["boot"]["warm"]["ready_ms"]["p50"],
        "idle_rss_mb": round(st["idle"]["rss_kb_end"] / 1024, 1),
        "idle_footprint_mb": bytes_to_mb(st["idle"]["footprint_bytes"]),
        "rss_after_chat_mb": st["memory"]["rss_kb_after_chat"] / 1024,
        "footprint_after_chat_mb": bytes_to_mb(st["memory"]["footprint_bytes_after_chat"]),
        "rss_after_load_mb": st["memory"]["rss_kb_after_load"] / 1024,
        "footprint_after_load_mb": bytes_to_mb(st["memory"]["footprint_bytes_after_load"]),
        "idle_cpu_percent": st["idle"]["cpu_percent"],
        "healthz_p50_ms": st["latency"]["healthz"]["ms"]["p50"],
        "sessions_p50_ms": st["latency"]["sessions"]["ms"]["p50"],
        "chat_turn_p50_ms": st["chat"]["ms"]["p50"],
        "chat_turn_p95_ms": st["chat"]["ms"]["p95"],
        "chat_ttft_p50_ms": st["chat"].get("ttft_ms", {}).get("p50"),
        "chat_ttft_p95_ms": st["chat"].get("ttft_ms", {}).get("p95"),
        "llm_calls_per_turn": st["chat"]["llm_calls_per_turn"],
        "peak_rss_mb": round(st["memory"]["peak_rss_kb_under_load"] / 1024, 1),
    }
    if "react" in st:
        s["react_turn_p50_ms"] = st["react"]["ms"].get("p50")
        s["react_turn_p95_ms"] = st["react"]["ms"].get("p95")
    for row in st["throughput"]:
        s["healthz_rps_c%d" % row["clients"]] = row["requests_per_second"]
    seeded = results.get("seeded_polling")
    if seeded:
        for name, ep in seeded["endpoints"].items():
            s["seeded_%s_p50_ms" % name] = ep["ms"].get("p50")
        s["gzip_avg_ratio"] = seeded["gzip"]["avg_ratio"]
    return s


def report(results, compare):
    e, s, st = results["environment"], results["summary"], results["steady"]
    legacy_compare = compare is not None and compare.get("schema", 1) < 2
    changed_measurements = {
        "rss_after_chat_mb",
        "footprint_after_chat_mb",
        "rss_after_load_mb",
        "footprint_after_load_mb",
        "peak_rss_mb",
    }
    lines = [
        "# RushDino performance snapshot",
        "",
        "Run `%s` at %s on %s (%s, %s cores, %s GB), %s, commit `%s`%s."
        % (
            results["run"]["id"],
            results["run"]["started_utc"],
            e["os"],
            e.get("cpu", "unknown CPU"),
            e["cpu_count"],
            e.get("memory_gb", "?"),
            e["rustc"],
            e["commit"][:12],
            " (dirty)" if e["dirty"] else "",
        ),
        "",
        "Reproduce: `%s`" % results["run"]["command"],
        "",
        "Load average (1, 5, 15 min) was %s at the start and %s at the end.%s"
        % (
            e["load_average_start"],
            e["load_average_end"],
            " Other work was using the CPU, so treat throughput and tail latencies as noisy."
            if max(e["load_average_start"][0], e["load_average_end"][0]) > e["cpu_count"] / 2
            else "",
        ),
        "",
        "## Summary",
        "",
        "| Metric | Value |" + (" Baseline | Change |" if compare else ""),
        "| --- | ---: |" + (" ---: | ---: |" if compare else ""),
    ]
    for key, value in s.items():
        display = round(value, 3) if isinstance(value, float) and key.endswith("_mb") else ("—" if value is None else value)
        row = "| %s | %s |" % (key, display)
        if compare:
            old = (compare.get("summary") or {}).get(key)
            incompatible = legacy_compare and key in changed_measurements
            if incompatible and old is not None:
                delta = "not comparable"
            else:
                delta = "%+.1f%%" % ((value - old) / old * 100) if isinstance(old, (int, float)) and old and isinstance(value, (int, float)) else "—"
            old_display = round(old, 3) if isinstance(old, float) and key.endswith("_mb") else ("—" if old is None else old)
            row += " %s | %s |" % (old_display, delta)
        lines.append(row)

    if legacy_compare:
        lines += [
            "",
            "Schema-1 baselines sampled post-chat memory immediately after timed load and chat, "
            "and their load peak RSS sampler also included chat. Schema 2+ samples chat memory "
            "after settling and before timed load, then measures load separately. Post-chat memory "
            "and peak RSS have no percentage comparison across these schemas.",
        ]

    lines += [
        "",
        "## Streaming & Chat",
        "",
        "| Scenario | Turns | LLM calls/turn | TTFT p50 ms | TTFT p95 ms | Turn p50 ms | Turn p95 ms |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for label, block in [("chat (multi-chunk SSE)", st["chat"]), *([("react (4x read + redaction)", st["react"])] if "react" in st else [])]:
        ttft = block.get("ttft_ms") or {}
        lines.append(
            "| %s | %d | %s | %s | %s | %s | %s |"
            % (
                label,
                block["turns"],
                block["llm_calls_per_turn"],
                ttft.get("p50", "—"),
                ttft.get("p95", "—"),
                block["ms"].get("p50", "—"),
                block["ms"].get("p95", "—"),
            )
        )

    seeded = results.get("seeded_polling")
    if seeded:
        c = seeded["counts"]
        lines += [
            "",
            "## Seeded-DB Polling",
            "",
            "Seeded %d `messages`, %d `agent_messages`, %d `runtime_runs`, %d `trace_spans` in %.1f ms; %d signed requests per endpoint."
            % (c["messages"], c["agent_messages"], c["runtime_runs"], c["trace_spans"], seeded["seed_ms"], seeded["requests_per_endpoint"]),
            "",
            "| Endpoint | Cold ms | p50 ms | p95 ms | p99 ms | Payload bytes |",
            "| --- | ---: | ---: | ---: | ---: | ---: |",
        ]
        for ep in seeded["endpoints"].values():
            m = ep["ms"]
            lines.append(
                "| `%s` | %s | %s | %s | %s | %d |"
                % (ep["path"], ep["first_ms"], m.get("p50"), m.get("p95"), m.get("p99"), ep["payload_bytes"])
            )
        gz = seeded["gzip"]
        lines += [
            "",
            "## Gzip Compression (%d/%d endpoints compressed)" % (gz["compressed_count"], gz["total_count"]),
            "",
            "| Endpoint | Encoding | Wire bytes | Decoded bytes | Ratio |",
            "| --- | --- | ---: | ---: | ---: |",
        ]
        for row in gz["endpoints"]:
            lines.append(
                "| `%s` | %s | %d | %d | %.3f |"
                % (row["path"], row["content_encoding"], row["wire_bytes"], row["decoded_bytes"], row["ratio"])
            )

    lines += ["", "## Load (`GET /healthz`)", "", "| Clients | req/s | p50 ms | p99 ms | Status |", "| ---: | ---: | ---: | ---: | --- |"]
    for row in st["throughput"]:
        lines.append(
            "| %d | %s | %s | %s | %s |"
            % (row["clients"], row["requests_per_second"], row["ms"].get("p50"), row["ms"].get("p99"), ", ".join("%s×%d" % kv for kv in row["status"].items()))
        )
    lines += [
        "",
        "## Mock upstream",
        "",
        "The local OpenRouter-compatible mock answered %d completions (%d text chunks/reply, %d tool-call rounds) and %d bundled-asset downloads; unhandled requests: %s."
        % (
            results["upstream"]["llm_calls"],
            results["upstream"]["stream_chunks_per_reply"],
            results["upstream"]["tool_call_rounds"],
            results["upstream"]["asset_requests"],
            ", ".join(results["upstream"]["unhandled"]) or "none",
        ),
        "",
        "## Definitions",
        "",
        "- **Binary size**: executable selected by `--binary`, or the default release `rushdino` (LTO, `codegen-units = 1`). Explicit executables retain their supplied build profile.",
        "- **Binary identity**: SHA256 of each executable used by this run, recorded alongside byte sizes in `results.json`.",
        "- **Cold boot**: spawn to first `GET /healthz` 200 on an empty home, so it includes creating the home and running every migration.",
        "- **Warm boot**: the same, on a home whose database is already migrated.",
        "- **TTFT**: server-recorded `ttftMs` on `llm_call` trace spans (request start to first non-empty SSE delta from the mock upstream).",
        "- **Chat turn**: signed `POST /api/chat` against the OpenRouter loopback profile with multi-chunk SSE streaming.",
        "- **Multi-tool ReAct**: signed `POST /api/chat` triggering 4 parallel `read` calls over a fixture containing secret literals to exercise tool orchestration and `SecretRedactor`.",
        "- **Seeded-DB polling**: signed GET latency over a migrated SQLite database pre-populated with realistic history rows.",
        "- **Gzip compression**: signed GET with `Accept-Encoding: gzip`, verifying `Content-Encoding: gzip` and wire vs decoded JSON payload size.",
        "",
    ]
    return "\n".join(lines)


def resolve_params(parser):
    raw = parser.parse_args()
    defaults = MODE_DEFAULTS[raw.mode]
    for key, value in defaults.items():
        if getattr(raw, key) is None:
            setattr(raw, key, value)
    return raw


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--mode", choices=["full", "quick"], default="full", help="preset workload scale (default: full)")
    parser.add_argument("--quick", action="store_const", const="quick", dest="mode", help="shorthand for --mode quick")
    parser.add_argument("--skip-build", action="store_true", help="use the existing release binary without rebuilding")
    parser.add_argument("--binary", type=Path, help="benchmark this pinned server executable without rebuilding")
    parser.add_argument("--boots", type=int, default=None, help="cold/warm boot iterations (full: 5, quick: 1)")
    parser.add_argument("--requests", type=int, default=None, help="latency requests per endpoint (full: 300, quick: 30)")
    parser.add_argument("--chat-turns", type=int, default=None, help="measured streaming chat turns (full: 30, quick: 5)")
    parser.add_argument("--react-turns", type=int, default=None, help="multi-tool ReAct + redaction turns (full: 5, quick: 2)")
    parser.add_argument("--stream-chunks", type=int, default=None, help="SSE text delta chunks per mock reply (full: 64, quick: 50)")
    parser.add_argument("--stream-chunk-delay-ms", type=float, default=None, help="delay between SSE delta chunks in ms (full: 1.0, quick: 0.5)")
    parser.add_argument("--seeded-requests", type=int, default=None, help="signed polling requests per seeded-DB endpoint (full: 100, quick: 20)")
    parser.add_argument("--seed-messages", type=int, default=None, help="seeded rows in messages (full: 5000, quick: 500)")
    parser.add_argument("--seed-agent-messages", type=int, default=None, help="seeded rows in agent_messages (full: 2500, quick: 250)")
    parser.add_argument("--seed-runs", type=int, default=None, help="seeded rows in runtime_runs (full: 1000, quick: 150)")
    parser.add_argument("--seed-spans", type=int, default=None, help="seeded rows in trace_spans (full: 2500, quick: 300)")
    parser.add_argument("--concurrency", type=int, nargs="+", default=None, help="concurrent HTTP load clients (full: 1 8 32, quick: 1 8)")
    parser.add_argument("--load-seconds", type=float, default=None, help="seconds per load round (full: 3.0, quick: 1.0)")
    parser.add_argument("--load-rounds", type=int, default=None, help="rounds per concurrency level (full: 3, quick: 1)")
    parser.add_argument("--idle", type=float, default=None, help="idle observation seconds (full: 10.0, quick: 1.0)")
    parser.add_argument("--settle", type=float, default=None, help="quiet settle seconds between stages (full: 3.0, quick: 0.5)")
    parser.add_argument("--out", type=Path, default=ROOT / "dist" / "benchmarks", help="output directory root")
    parser.add_argument("--compare", type=Path, help="results.json of an earlier run")
    return parser


def main():
    params = resolve_params(build_parser())

    atexit.register(cleanup)
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, lambda *_: sys.exit(130))

    started = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0, tzinfo=None)
    env = environment()
    run_id = "%s-%s%s" % (started.strftime("%Y%m%dT%H%M%SZ"), env["commit"][:8], "-dirty" if env["dirty"] else "")
    out = params.out / run_id
    out.mkdir(parents=True)

    if not params.skip_build and params.binary is None:
        print("building release rushdino ...", flush=True)
        subprocess.run(["cargo", "build", "--release", "-p", "rushdino-cli"], check=True, cwd=ROOT)
    if params.binary is not None:
        binary = params.binary.resolve(strict=True)
    else:
        target = Path(json.loads(run(["cargo", "metadata", "--no-deps", "--format-version", "1"]))["target_directory"])
        binary = target / "release" / "rushdino"
    binary_paths = {"rushdino": binary}
    binaries = {name: path.stat().st_size for name, path in binary_paths.items()}
    binary_sha256 = {}
    for name, path in binary_paths.items():
        digest = hashlib.sha256()
        with path.open("rb") as executable:
            for chunk in iter(lambda: executable.read(1024 * 1024), b""):
                digest.update(chunk)
        binary_sha256[name] = digest.hexdigest()

    parent = Path(tempfile.mkdtemp(prefix="rushdino-bench-"))
    llm = MockUpstream(
        out / "upstream.log",
        stream_chunks=params.stream_chunks,
        stream_chunk_delay_ms=params.stream_chunk_delay_ms,
    )
    threading.Thread(target=llm.serve_forever, daemon=True).start()
    seeded = None
    try:
        with open(out / "server.log", "a") as log:
            print("cold boots ...", flush=True)
            cold = boot_series(binary, parent, llm, log, params.boots, warm=False)
            print("warm boots ...", flush=True)
            warm = boot_series(binary, parent, llm, log, params.boots, warm=True)
            print("steady state: idle, latency, chat, react, memory, load ...", flush=True)
            steady = steady_state(binary, parent, llm, log, params)
            if params.seeded_requests > 0:
                print("seeded-DB polling & gzip check ...", flush=True)
                seeded = seeded_db_benchmark(binary, parent, llm, log, params)
    finally:
        cleanup()
        llm.shutdown()
        shutil.rmtree(parent, ignore_errors=True)

    env["load_average_end"] = [round(x, 2) for x in os.getloadavg()]
    leaked = [p.pid for p in SPAWNED if p.poll() is None]
    if leaked:
        raise SystemExit("server processes still running: %s" % leaked)

    results = {
        "schema": 3,
        "run": {
            "id": run_id,
            "started_utc": started.isoformat() + "Z",
            "command": "python3 scripts/benchmark.py " + " ".join(sys.argv[1:]),
            "params": {k: (str(v) if isinstance(v, Path) else v) for k, v in vars(params).items()},
        },
        "environment": env,
        "binaries": binaries,
        "binary_sha256": binary_sha256,
        "boot": {"cold": cold, "warm": warm},
        "steady": steady,
        "seeded_polling": seeded,
        "upstream": {
            "llm_calls": llm.calls,
            "tool_call_rounds": llm.tool_call_rounds,
            "chunks_emitted": llm.chunks_emitted,
            "stream_chunks_per_reply": params.stream_chunks,
            "asset_requests": llm.assets,
            "unhandled": sorted(set(llm.unhandled)),
        },
    }
    results["summary"] = summarize(results)
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    baseline = json.loads(params.compare.read_text()) if params.compare else None
    text = report(results, baseline)
    (out / "REPORT.md").write_text(text)
    print(text)
    print("artifacts: %s" % out)


if __name__ == "__main__":
    main()
