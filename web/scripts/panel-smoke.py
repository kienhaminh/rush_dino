#!/usr/bin/env python3
"""Exercise production OpenUI delivery and lifecycle in Chromium.

This crosses the real agent message tool, server snapshot/state/action APIs,
web gateway, built OpenUI iframe, and the inline transcript panel. It
intentionally does not construct a PanelDocument in the test browser.
"""

import argparse
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.error
import urllib.request
from datetime import datetime, timezone
from urllib.parse import quote

from playwright.sync_api import expect, sync_playwright


ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUTPUT = ROOT / "dist/openui-integration/browser"
spec = importlib.util.spec_from_file_location(
    "openui_benchmark_fixture", ROOT / "scripts/benchmark.py"
)
fixture = importlib.util.module_from_spec(spec)
assert spec and spec.loader
spec.loader.exec_module(fixture)

PROJECT_NAMES = [
    "Zulu OpenUI Fixture",
    "Alpha OpenUI Fixture",
    "Delta OpenUI Fixture",
    "Beta OpenUI Fixture",
    "Gamma OpenUI Fixture " + "G" * 48,
]
VALID_SOURCE = (
    'root = Panel([Text("Project snapshot"), Metrics("projects"), '
    'DataTable("projects"), Checklist()])'
)
INVALID_SOURCES = {
    "malformed": 'root = Panel([Text("',
    "unknown-component": 'root = Panel([Mystery("projects")])',
    "expression": 'root = Panel([Metrics("projects" + "other")])',
}
FALLBACK_PREFIX = "OpenUI browser fixture"
TRANSCRIPT_MESSAGES = 50
# Mirrors PanelHost's UNMOUNT_MARGIN: panels stay mounted within this distance.
UNMOUNT_MARGIN_PX = 800
PANEL = 'section[aria-label="Interactive panel"]'
FRAME = 'iframe[title="Interactive snapshot"]'


class OpenUIProvider(fixture.MockUpstreamHandler):
    """Return message-tool calls for tagged turns and a normal final answer."""

    def do_POST(self):
        if self.path.split("?")[0] != "/v1/chat/completions":
            return self._unhandled()
        payload = json.loads(self._body())
        messages = payload.get("messages", [])
        last_user = max(
            (index for index, message in enumerate(messages) if message.get("role") == "user"),
            default=-1,
        )
        prompt = str(messages[last_user].get("content", "")) if last_user >= 0 else ""
        tool_result = any(
            message.get("role") == "tool" for message in messages[last_user + 1 :]
        )
        with self.server.lock:
            self.server.calls += 1
            self.server.turns.append(prompt[:500])

        if tool_result:
            delta = {"content": "I prepared the requested project snapshot."}
            finish_reason = "stop"
        else:
            case = next(
                (
                    marker
                    for marker in ["valid", *INVALID_SOURCES]
                    if f"panel-case:{marker}" in prompt
                ),
                None,
            )
            if case is None:
                delta = {"content": "Local OpenUI browser fixture reply."}
                finish_reason = "stop"
            else:
                source = VALID_SOURCE if case == "valid" else INVALID_SOURCES[case]
                arguments = {
                    "fallbackText": f"{FALLBACK_PREFIX}: {case}",
                    "blocks": [
                        {
                            "type": "openui",
                            "source": source,
                            "bindings": [{"name": "projects", "kind": "projects"}],
                        }
                    ],
                }
                with self.server.lock:
                    self.server.proposals.append({"case": case, "source": source})
                delta = {
                    "tool_calls": [
                        {
                            "index": 0,
                            "id": f"panel-smoke-{time.time_ns()}",
                            "type": "function",
                            "function": {
                                "name": "message",
                                "arguments": json.dumps(arguments),
                            },
                        }
                    ]
                }
                finish_reason = "tool_calls"

        chunk = {
            "choices": [
                {"index": 0, "delta": delta, "finish_reason": finish_reason}
            ],
            "usage": {"prompt_tokens": 40, "completion_tokens": 5, "total_tokens": 45},
        }
        body = ("data: %s\n\ndata: [DONE]\n\n" % json.dumps(chunk)).encode()
        try:
            self._reply(200, body, "text/event-stream")
        except (BrokenPipeError, ConnectionResetError):
            pass


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def wait_http(url, process, label, timeout=60):
    deadline = time.monotonic() + timeout
    last_error = None
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"{label} exited with code {process.returncode}")
        try:
            with urllib.request.urlopen(url, timeout=1) as response:
                if response.status == 200:
                    return
                last_error = f"HTTP {response.status}"
        except (OSError, urllib.error.URLError) as error:
            last_error = str(error)
            time.sleep(0.1)
    raise RuntimeError(f"{label} did not become ready: {last_error}")


def run_api(client, method, path, payload=None, expected=(200, 201)):
    status, raw, _ = client.request(method, path, payload)
    try:
        value = json.loads(raw) if raw else None
    except json.JSONDecodeError:
        value = raw.decode(errors="replace")
    if status not in expected:
        raise AssertionError(f"{method} {path}: HTTP {status}: {value}")
    return status, value


def start_backend(binary, home, port, upstream, log, processes):
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("RUSHDINO_", "RUSH_DINO_"))
    }
    env.update(
        RUSHDINO_HOME=str(home),
        RUSHDINO_ASSETS_BASE=upstream.base_url + "/assets",
        RUST_LOG="info",
    )
    process = subprocess.Popen(
        [str(binary)],
        env=env,
        cwd=home,
        stdout=log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    processes["backend"] = process
    wait_http(f"http://127.0.0.1:{port}/healthz", process, "Rust server")
    return process


def start_gateway(home, backend_port, web_port, log, processes):
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("RUSHDINO_", "RUSH_DINO_"))
    }
    env.update(
        RUSHDINO_HOME=str(home),
        RUSHDINO_SERVER_URL=f"http://127.0.0.1:{backend_port}",
        RUSHDINO_WEB_PORT=str(web_port),
    )
    process = subprocess.Popen(
        ["bun", "server.mjs"],
        env=env,
        cwd=ROOT / "web",
        stdout=log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    processes["gateway"] = process
    wait_http(f"http://127.0.0.1:{web_port}/healthz", process, "web gateway")
    return process


def stop_process(process):
    if process is None or process.poll() is not None:
        return
    try:
        os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=15)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait()
    except ProcessLookupError:
        pass


def attach_browser_observers(page, records, errors, action_requests, conflicts, diagnostics):
    def inspect_panel_frame(frame):
        if frame.parent_frame is None:
            return
        try:
            snapshot = frame.evaluate(
                """() => ({
                  url: location.href,
                  origin: location.origin,
                  readyState: document.readyState,
                  bodyText: document.body?.innerText ?? '',
                  bodyHtml: document.body?.innerHTML ?? '',
                  cryptoSubtleAvailable: Boolean(globalThis.crypto?.subtle),
                  scripts: [...document.scripts].map(script => ({src: script.src, type: script.type}))
                })"""
            )
            diagnostics.append({"type": "panelFrameLoad", **snapshot})
        except Exception as error:
            diagnostics.append({"type": "panelFrameLoadError", "url": frame.url, "error": str(error)})

    page.on("frameattached", lambda frame: frame.on("load", lambda: inspect_panel_frame(frame)))

    def on_request(request):
        try:
            frame = request.frame
            parent_frame = frame.parent_frame
            frame_url = frame.url
            child_frame = parent_frame is not None
        except Exception:
            frame_url, child_frame = "detached", False
        row = {
            "url": request.url,
            "method": request.method,
            "frameUrl": frame_url,
            "childFrame": child_frame,
        }
        if "/panels/" in request.url and request.url.endswith("/state"):
            try:
                row["body"] = request.post_data_json
            except Exception:
                row["body"] = request.post_data
        records.append(row)
        if "/panels/" in request.url and request.url.endswith("/actions"):
            action_requests.append(row)

    page.on("request", on_request)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on(
        "console",
        lambda message: diagnostics.append(
            {"type": "console", "level": message.type, "text": message.text}
        ),
    )
    page.on(
        "requestfailed",
        lambda request: diagnostics.append(
            {"type": "requestFailed", "url": request.url, "failure": request.failure}
        ),
    )

    def on_response(response):
        if "/openui/" in response.url:
            headers = response.headers
            diagnostics.append(
                {
                    "type": "panelResponse",
                    "url": response.url,
                    "status": response.status,
                    "contentType": headers.get("content-type"),
                    "contentSecurityPolicy": headers.get("content-security-policy"),
                }
            )
        if "/panels/" in response.url and response.url.endswith("/state"):
            try:
                response_body = response.json()
            except Exception as error:
                response_body = {"decodeError": str(error)}
            diagnostics.append(
                {
                    "type": "panelStateResponse",
                    "status": response.status,
                    "requestBody": response.request.post_data_json,
                    "body": response_body,
                }
            )
        if response.status == 409 and "/panels/" in response.url and response.url.endswith("/state"):
            conflicts.append({"url": response.url, "status": response.status})

    page.on("response", on_response)


def wait_chat(page):
    expect(page.locator('textarea[aria-label="Message RushDino"]')).to_be_visible(
        timeout=30_000
    )


def authenticated_probe(function_source):
    """Authenticate only this top-level test probe, never the app or its frames."""
    return """(...args) => {
      if (window !== window.top) throw new Error('Authenticated probes require the workspace page');
      const fetch = (input, init = {}) => {
        const url = new URL(String(input), location.href);
        const headers = new Headers(init.headers);
        if (url.origin === location.origin && url.pathname.startsWith('/api/')) {
          const session = localStorage.getItem('rushdino.browser-session');
          if (session) headers.set('x-rushdino-session', session);
        }
        return window.fetch(input, {...init, headers, credentials: 'omit', redirect: 'error'});
      };
      return (""" + function_source + """)(...args);
    }"""


def browser_session_storage(context, origin):
    """Transfer one origin's session to the second client without copying cookies."""
    entries = [
        entry
        for item in context.storage_state()["origins"] if item["origin"] == origin
        for entry in item["localStorage"] if entry["name"] == "rushdino.browser-session"
    ]
    assert entries, "The first browser context has no workspace session"
    return {"cookies": [], "origins": [{"origin": origin, "localStorage": entries}]}


def send_panel_prompt(page, marker, expected_panel_count):
    composer = page.locator('textarea[aria-label="Message RushDino"]')
    composer.fill(f"Please show me the project snapshot. panel-case:{marker}")
    page.get_by_role("button", name="Send message").click()
    page.wait_for_function(
        authenticated_probe("""async marker => {
          const [conversationResponse, runsResponse] = await Promise.all([
            fetch('/api/conversations/desktop'),
            fetch('/api/runs?conversationId=desktop&kind=assistant&limit=1')
          ]);
          if (!conversationResponse.ok || !runsResponse.ok) return false;
          const conversation = await conversationResponse.json();
          const runs = await runsResponse.json();
          return conversation.messages.some(message =>
            message.role === 'user' && message.content.includes(marker)
          ) && runs.items?.[0]?.state === 'completed';
        }"""),
        arg=f"panel-case:{marker}",
        timeout=90_000,
    )
    expect(page.locator(PANEL)).to_have_count(expected_panel_count, timeout=30_000)


def panel_metadata(page, marker):
    return page.evaluate(
        authenticated_probe("""async marker => {
          const response = await fetch('/api/conversations/desktop');
          if (!response.ok) throw new Error(`Conversation read failed: ${response.status}`);
          const conversation = await response.json();
          const message = [...conversation.messages].reverse().find(candidate => {
            const rich = candidate.rich_content ?? candidate.richContent;
            return candidate.role === 'assistant' && rich?.blocks?.some(block =>
              block.type === 'openui' && block.panel?.source?.includes(marker)
            );
          });
          if (!message) return null;
          const rich = message.rich_content ?? message.richContent;
          const block = rich.blocks.find(candidate => candidate.type === 'openui');
          return {messageId: message.id, panel: block.panel};
        }"""),
        marker,
    )


def state_path(meta):
    return (
        f"/api/conversations/desktop/messages/{quote(meta['messageId'], safe='')}"
        f"/panels/{quote(meta['panel']['panelId'], safe='')}/state"
    )


def read_panel_state(page, meta):
    return page.evaluate(
        authenticated_probe("""async path => {
          const response = await fetch(path);
          return {status: response.status, body: await response.json()};
        }"""),
        state_path(meta),
    )


def wait_panel_values(page, meta, expected, output, diagnostics):
    page.wait_for_function(
        authenticated_probe("""async ({path, expected}) => {
          const response = await fetch(path);
          if (!response.ok) return false;
          const saved = await response.json();
          return JSON.stringify(saved.values) === JSON.stringify(expected);
        }"""),
        arg={"path": state_path(meta), "expected": expected},
        timeout=15_000,
    )
    result = read_panel_state(page, meta)
    assert result["status"] == 200, result
    if result["body"]["values"] != expected:
        page.screenshot(path=str(output / "panel-state-mismatch.png"), full_page=True)
        try:
            controls = page.frame_locator(FRAME).first.locator("body").evaluate(
                """body => ({
                  selects: [...body.querySelectorAll('select')].map(node => ({label: node.getAttribute('aria-label'), value: node.value})),
                  reviewed: body.querySelector('input[type=checkbox]')?.checked
                })"""
            )
        except Exception as error:
            controls = {"error": str(error)}
        raise AssertionError(
            {
                "expected": expected,
                "actual": result,
                "controls": controls,
                "bridgeMessages": page.evaluate("window.__openuiTestMessages ?? []"),
                "stateRequestsAndResponses": [
                    event
                    for event in diagnostics
                    if event.get("type") == "panelStateResponse"
                ],
            }
        )
    return result["body"]


def panel_section(page, index):
    return page.locator(PANEL).nth(index)


def show_panel(page, index, output, diagnostics):
    """Scroll an inline panel into view and wait for its renderer to mount."""
    section = panel_section(page, index)
    section.scroll_into_view_if_needed()
    wait_panel_ready(page, section, output, diagnostics)
    return section.frame_locator(FRAME)


def transcript_viewport(page):
    return page.locator(f'[data-slot="scroll-area-viewport"]:has({PANEL})').first


def scroll_transcript(page, position):
    """Scroll the chat viewport to 'top', 'bottom' or a pixel offset and settle."""
    viewport = transcript_viewport(page)
    viewport.evaluate(
        """(element, position) => {
          const top = position === 'top' ? 0
            : position === 'bottom' ? element.scrollHeight : position;
          element.scrollTo({top, behavior: 'instant'});
        }""",
        position,
    )
    page.wait_for_timeout(400)


def mounted_frames(page):
    return page.locator(FRAME).count()


def choose(frame, label, option):
    """Pick an option from a panel Select, which is a listbox rather than a native select."""
    frame.get_by_label(label, exact=True).click()
    frame.get_by_role("option", name=option, exact=True).click()


def chosen(frame, label):
    return frame.get_by_label(label, exact=True).inner_text().strip()


def assert_long_label_row_fits(frame, label, status):
    row = frame.locator("tbody tr").filter(
        has=frame.get_by_role("rowheader", name=label, exact=True)
    )
    expect(row).to_have_count(1)
    row.scroll_into_view_if_needed()
    expect(row.get_by_role("cell", name=status, exact=True)).to_be_visible()
    action = row.get_by_role("button", name=f"Open {label}", exact=True)
    expect(action).to_be_visible()
    expect(action).to_have_text("Open")

    metrics = row.evaluate(
        """row => {
          const wrap = row.closest('.panel-table-wrap');
          // The frame is sized to its content, so its own viewport bounds the panel.
          const frameBounds = {left: 0, right: window.innerWidth, top: 0,
            bottom: window.innerHeight, width: window.innerWidth,
            height: window.innerHeight};
          const cells = [...row.querySelectorAll(':scope > td')];
          const status = cells[0];
          const action = cells[1]?.querySelector('button');
          const rect = element => {
            const bounds = element.getBoundingClientRect();
            return {left: bounds.left, right: bounds.right, top: bounds.top,
              bottom: bounds.bottom, width: bounds.width, height: bounds.height};
          };
          return {
            viewportWidth: window.innerWidth,
            panelViewport: frameBounds,
            frameOverflow: document.documentElement.scrollHeight - window.innerHeight,
            wrapper: {...rect(wrap), clientWidth: wrap.clientWidth,
              scrollWidth: wrap.scrollWidth},
            row: rect(row),
            status: rect(status),
            action: rect(cells[1]),
            button: rect(action),
            buttonLabel: action.getAttribute('aria-label'),
            buttonText: action.textContent.trim()
          };
        }"""
    )
    wrapper = metrics["wrapper"]
    assert wrapper["scrollWidth"] <= wrapper["clientWidth"] + 1, metrics
    for name in ("status", "action", "button"):
        bounds = metrics[name]
        assert bounds["width"] > 0 and bounds["height"] > 0, metrics
        assert bounds["left"] >= wrapper["left"] - 1, metrics
        assert bounds["right"] <= wrapper["right"] + 1, metrics
        assert bounds["right"] <= metrics["viewportWidth"] + 1, metrics
        assert bounds["top"] >= metrics["panelViewport"]["top"] - 1, metrics
        assert bounds["bottom"] <= metrics["panelViewport"]["bottom"] + 1, metrics
    assert metrics["frameOverflow"] <= 1, metrics
    assert metrics["buttonLabel"] == f"Open {label}", metrics
    assert metrics["buttonText"] == "Open", metrics
    return metrics


def wait_panel_ready(page, section, output, diagnostics):
    try:
        expect(section.get_by_text("Panel ready", exact=True)).to_be_visible(timeout=15_000)
    except Exception:
        # Capture while Playwright is still active; the outer failure handler runs
        # after its context has closed and cannot take a useful screenshot.
        page.screenshot(path=str(output / "panel-not-ready.png"), full_page=True)
        snapshot = {
            "pageUrl": page.url,
            "visiblePageText": page.locator("body").inner_text(),
            "iframes": page.locator("iframe").evaluate_all(
                "frames => frames.map(frame => ({src: frame.src, title: frame.title, sandbox: frame.getAttribute('sandbox'), className: frame.className}))"
            ),
            "diagnostics": diagnostics,
            "testMessages": page.evaluate("window.__openuiTestMessages ?? []"),
        }
        iframe_locator = section.locator(FRAME)
        if iframe_locator.count():
            try:
                handle = iframe_locator.element_handle(timeout=1_000)
                child = handle.content_frame() if handle is not None else None
                if child is not None:
                    snapshot["iframeDocument"] = child.evaluate(
                        """() => ({
                          url: location.href,
                          origin: location.origin,
                          readyState: document.readyState,
                          bodyText: document.body?.innerText ?? '',
                          bodyHtml: document.body?.innerHTML ?? '',
                          scripts: [...document.scripts].map(script => ({src: script.src, type: script.type}))
                        })"""
                    )
            except Exception as error:
                snapshot["iframeEvaluationError"] = str(error)
        (output / "panel-not-ready.json").write_text(json.dumps(snapshot, indent=2) + "\n")
        raise


def openui_frame_requests(records):
    return [
        request
        for request in records
        if request["childFrame"]
        and "/openui/" in request["frameUrl"]
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument(
        "--keep-runtime",
        action="store_true",
        help="Keep the temporary database, Rust server, and web gateway for manual inspection.",
    )
    args = parser.parse_args()
    output = args.out.resolve()
    output.mkdir(parents=True, exist_ok=True)
    binary = Path(os.environ.get("RUSHDINO_WEB_SMOKE_BINARY", ROOT / "target/debug/rushdino-server"))
    if not binary.is_file():
        raise RuntimeError(f"Rust server binary is missing: {binary}; build it before running this browser test")
    for asset in [ROOT / "web/dist/index.html", ROOT / "web/dist/openui/panel.html"]:
        if not asset.is_file():
            raise RuntimeError(f"Production web asset is missing: {asset}; build web and OpenUI panel assets first")

    report = {
        "schemaVersion": 1,
        "startedAt": datetime.now(timezone.utc).isoformat(),
        "status": "running",
        "checks": {},
        "notes": [
            "Project-only fixture has one row status, so filtering is checked for persisted selection and row retention; name sorting has distinct labels and is checked against displayed order.",
            "The mock provider supplies only an OpenAI-compatible local completion; projects, panel documents, state, actions, and navigation use the real Rust server.",
        ],
    }
    processes = {}
    upstream = None
    upstream_thread = None
    backend_log = None
    gateway_log = None
    temporary = None
    kept_home = None
    browser = None

    try:
        temp_parent = Path("/private/tmp") if sys.platform == "darwin" else None
        temporary = tempfile.TemporaryDirectory(prefix="rushdino-openui-panel-", dir=temp_parent)
        parent = Path(temporary.name)
        upstream = fixture.MockUpstream(output / "provider.log")
        upstream.RequestHandlerClass = OpenUIProvider
        upstream.turns = []
        upstream.proposals = []
        upstream_thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        upstream_thread.start()

        backend_port, web_port = free_port(), free_port()
        home = fixture.make_home(parent, backend_port, upstream.base_url)
        kept_home = home
        backend_log = (output / "server.log").open("w", buffering=1)
        gateway_log = (output / "gateway.log").open("w", buffering=1)
        backend = start_backend(binary, home, backend_port, upstream, backend_log, processes)
        client = fixture.Client(backend_port)
        seeded = []
        for name in PROJECT_NAMES:
            _, project = run_api(
                client,
                "POST",
                "/api/projects",
                {"name": name, "description": "Disposable OpenUI browser fixture."},
                expected=(201,),
            )
            seeded.append(project)
        seeded_names = [project["name"] for project in seeded]
        assert sorted(seeded_names, key=str.casefold) == sorted(PROJECT_NAMES, key=str.casefold)
        report["fixture"] = {"projectCount": len(seeded), "projectNames": seeded_names}
        start_gateway(home, backend_port, web_port, gateway_log, processes)
        base = f"http://127.0.0.1:{web_port}"
        report["runtime"] = {
            "webUrl": base + "/chat",
            "backendPort": backend_port,
            "gatewayPort": web_port,
            "home": str(home) if args.keep_runtime else "temporary; removed after run",
            "retained": args.keep_runtime,
        }

        browser_records = []
        browser_errors = []
        browser_diagnostics = []
        action_requests = []
        conflict_responses = []
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(channel="chrome", headless=True)
            context = browser.new_context(viewport={"width": 1280, "height": 850})
            context.add_init_script(
                """window.__openuiTestMount = null;
                window.__openuiTestMessages = [];
                const reportOpenUITestEvent = detail => {
                  const message = {__openuiTestDiagnostic: detail};
                  if (window.parent === window) window.__openuiTestMessages.push(message);
                  else window.parent.postMessage(message, '*');
                };
                window.addEventListener('message', event => {
                  if (event.source === window.parent && event.data?.panel) {
                    window.__openuiTestMount = event.data;
                    if (window.parent !== window)
                      window.parent.postMessage({__openuiTestDiagnostic: {
                        type: 'mountReceived', eventOrigin: event.origin,
                        panelId: event.data.panel.panelId,
                        generationId: event.data.generationId,
                        iframeOrigin: location.origin,
                        cryptoSubtleAvailable: Boolean(globalThis.crypto?.subtle)
                      }}, '*');
                  }
                  if (event.data?.__openuiTestDiagnostic || event.data?.protocolVersion === 1) {
                    const sourceIsPanelFrame = [...document.querySelectorAll('iframe')]
                      .some(frame => frame.contentWindow === event.source);
                    window.__openuiTestMessages.push({
                      type: 'message', eventOrigin: event.origin, sourceIsPanelFrame,
                      data: event.data
                    });
                  }
                });
                window.addEventListener('error', event => reportOpenUITestEvent({
                  type: 'error', message: event.message, filename: event.filename,
                  line: event.lineno, column: event.colno
                }));
                window.addEventListener('unhandledrejection', event => reportOpenUITestEvent({
                  type: 'unhandledrejection', reason: String(event.reason)
                }));
                window.addEventListener('securitypolicyviolation', event => reportOpenUITestEvent({
                  type: 'securitypolicyviolation', blockedURI: event.blockedURI,
                  violatedDirective: event.violatedDirective, effectiveDirective: event.effectiveDirective,
                  sourceFile: event.sourceFile, line: event.lineNumber
                }));"""
            )
            page = context.new_page()
            attach_browser_observers(
                page, browser_records, browser_errors, action_requests, conflict_responses, browser_diagnostics
            )
            # A one-time launch link starts the gateway's browser session (ADR 0063).
            _, launch = run_api(client, "POST", "/api/web/launch-tokens", {})
            page.goto(f"{base}/?launch={launch['token']}", wait_until="domcontentloaded")
            page.goto(base + "/chat", wait_until="domcontentloaded")
            wait_chat(page)

            send_panel_prompt(page, "valid", 1)
            meta = panel_metadata(page, "root = Panel")
            assert meta, "Real message-tool output did not contain an OpenUI panel"
            panel = meta["panel"]
            assert panel["version"] == 1
            assert panel["libraryId"] == "rushdino"
            assert panel["libraryVersion"] == "1"
            assert panel["sourceHash"] == hashlib.sha256(panel["source"].encode()).hexdigest()
            datetime.fromisoformat(panel["snapshotAt"].replace("Z", "+00:00"))
            rows = panel["dataBindings"]["projects"]["rows"]
            assert len(rows) == len(seeded), {"expected": len(seeded), "rows": rows}
            assert {row["id"] for row in rows} == {project["id"] for project in seeded}
            binding = panel["dataBindings"]["projects"]
            assert binding["title"] == "Projects" and binding["entityType"] == "project"
            expected_counts = {}
            for row in rows:
                expected_counts[row["status"]] = expected_counts.get(row["status"], 0) + 1
            assert {
                count["label"]: count["value"] for count in binding["counts"]
            } == expected_counts
            assert sum(count["value"] for count in binding["counts"]) == len(rows)
            assert {
                (action["id"], action["entityType"], action["entityId"])
                for action in panel["actions"]
            } == {
                (f"projects:{row['id']}", "project", row["id"])
                for row in rows
            }
            assert panel["scopeProjectId"] is None
            assert all(name in panel["fallbackText"] for name in seeded_names)
            report["checks"]["agentToolAndSnapshot"] = {
                "passed": True,
                "messageId": meta["messageId"],
                "panelId": panel["panelId"],
                "rowCount": len(rows),
                "countValues": panel["dataBindings"]["projects"]["counts"],
                "actionCount": len(panel["actions"]),
            }

            # The panel renders inline under the agent text without any click.
            first = panel_section(page, 0)
            expect(page.get_by_role("button", name="Open interactive view")).to_have_count(0)
            explanation = page.get_by_text(f"{FALLBACK_PREFIX}: valid", exact=True)
            expect(explanation).to_be_visible()
            assert explanation.bounding_box()["y"] < first.bounding_box()["y"], "Agent text is not above its panel"
            frame = show_panel(page, 0, output, browser_diagnostics)
            expect(frame.get_by_role("heading", name="Projects").first).to_be_visible()
            expect(frame.get_by_role("table")).to_be_visible()
            displayed_counts = frame.locator("dl.panel-metrics").evaluate(
                "dl => [...dl.children].map(row => [row.querySelector('dt')?.textContent.trim(), Number(row.querySelector('dd')?.textContent.trim())])"
            )
            assert dict(displayed_counts) == expected_counts, displayed_counts
            displayed_names = frame.locator("tbody tr").evaluate_all(
                "rows => rows.map(row => row.querySelector('th')?.textContent.trim())"
            )
            expected_names = sorted(seeded_names, key=str.casefold)
            assert displayed_names == expected_names, {
                "expected": expected_names,
                "displayed": displayed_names,
            }
            long_label = max(seeded_names, key=len)
            long_status = next(row["status"] for row in rows if row["label"] == long_label)
            desktop_long_row = assert_long_label_row_fits(frame, long_label, long_status)
            page.screenshot(path=str(output / "desktop-long-label-row.png"), full_page=True)
            choose(frame, "Filter Projects by status", "active")
            expect(frame.locator("tbody tr")).to_have_count(len(seeded))
            choose(frame, "Sort Projects", "Status")
            frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True).check()
            saved = wait_panel_values(
                page,
                meta,
                {"filter": "active", "sort": "status", "reviewed": True},
                output,
                browser_diagnostics,
            )
            assert saved["version"] >= 3, saved
            page.screenshot(path=str(output / "desktop-panel.png"), full_page=True)
            report["checks"]["inlineMount"] = {
                "passed": True,
                "openButtons": 0,
                "mountedWithoutClick": True,
            }

            frame_handle = first.locator(FRAME).element_handle()
            assert frame_handle is not None
            iframe_frame = frame_handle.content_frame()
            assert iframe_frame is not None
            assert iframe_frame.evaluate("self.origin") == "null"
            assert first.locator(FRAME).get_attribute("sandbox") == "allow-scripts"
            blocked_fetch = iframe_frame.evaluate(
                """async () => {
                  try { await fetch('/api/projects'); return false; }
                  catch { return true; }
                }"""
            )
            assert blocked_fetch, "Sandboxed panel unexpectedly fetched a privileged API"
            panel_requests = openui_frame_requests(browser_records)
            assert not any("/api/" in request["url"] for request in panel_requests), panel_requests
            report["checks"]["iframeIsolation"] = {
                "passed": True,
                "opaqueOrigin": True,
                "sandbox": "allow-scripts",
                "apiRequestsFromPanel": 0,
            }

            page.reload(wait_until="domcontentloaded")
            wait_chat(page)
            frame = show_panel(page, 0, output, browser_diagnostics)
            assert chosen(frame, "Filter Projects by status") == "active"
            assert chosen(frame, "Sort Projects") == "Status"
            expect(frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)).to_be_checked()

            stop_process(backend)
            backend = start_backend(binary, home, backend_port, upstream, backend_log, processes)
            page.reload(wait_until="domcontentloaded")
            wait_chat(page)
            frame = show_panel(page, 0, output, browser_diagnostics)
            assert chosen(frame, "Filter Projects by status") == "active"
            assert chosen(frame, "Sort Projects") == "Status"
            expect(frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)).to_be_checked()
            state_after_restart = read_panel_state(page, meta)
            assert state_after_restart["status"] == 200
            assert state_after_restart["body"]["values"] == {
                "filter": "active",
                "sort": "status",
                "reviewed": True,
            }
            report["checks"]["browserReloadAndBackendRestartPersistence"] = {
                "passed": True,
                "version": state_after_restart["body"]["version"],
            }

            for case in INVALID_SOURCES:
                send_panel_prompt(page, case, page.locator(PANEL).count() + 1)
                section = page.locator(PANEL).last
                section.scroll_into_view_if_needed()
                fallback_started = time.monotonic()
                expect(
                    section.get_by_role("alert").filter(has_text="Interactive view unavailable")
                ).to_be_visible(timeout=12_000)
                expect(section.get_by_label("Interactive panel summary", exact=True)).to_contain_text(
                    seeded_names[0]
                )
                expect(page.get_by_text(f"{FALLBACK_PREFIX}: {case}", exact=True)).to_be_visible()
                fallback_seconds = round(time.monotonic() - fallback_started, 3)
                expect(section.locator(FRAME)).to_have_count(0)
                expect(section.get_by_role("button", name="Try again")).to_be_visible()
                page.screenshot(path=str(output / f"fallback-{case}.png"), full_page=True)
                report["checks"].setdefault("invalidSourceFallback", {})[case] = {
                    "passed": True,
                    "fallbackVisible": True,
                    "elapsedSeconds": fallback_seconds,
                }

            # Long transcript: renderers mount near the viewport and unmount far away.
            transcript_started = time.monotonic()
            filler_turns = 0
            while (
                page.evaluate(
                    authenticated_probe("async () => (await (await fetch('/api/conversations/desktop')).json()).messages.length")
                )
                < TRANSCRIPT_MESSAGES
            ):
                send_panel_prompt(page, "valid", page.locator(PANEL).count() + 1)
                filler_turns += 1
            message_count = page.evaluate(
                authenticated_probe("async () => (await (await fetch('/api/conversations/desktop')).json()).messages.length")
            )
            panel_count = page.locator(PANEL).count()
            scroll_transcript(page, "top")
            frame = show_panel(page, 0, output, browser_diagnostics)
            first_height = first.evaluate("element => element.getBoundingClientRect().height")
            panel_height = min(
                page.locator(PANEL).evaluate_all(
                    "nodes => nodes.map(node => node.getBoundingClientRect().height)"
                )
            )
            viewport_height = transcript_viewport(page).evaluate("element => element.clientHeight")
            renderer_cap = math.ceil((viewport_height + 2 * UNMOUNT_MARGIN_PX) / panel_height) + 1
            scroll_height = transcript_viewport(page).evaluate("element => element.scrollHeight")
            samples = []
            offset = 0
            while offset <= scroll_height:
                scroll_transcript(page, offset)
                samples.append(mounted_frames(page))
                offset += viewport_height // 2
            scroll_transcript(page, "bottom")
            page.wait_for_timeout(600)
            samples.append(mounted_frames(page))
            assert max(samples) <= renderer_cap, {"samples": samples, "cap": renderer_cap}
            assert first.locator(FRAME).count() == 0, "Scrolled-away panel kept its renderer"
            first_reserved = first.evaluate("element => element.getBoundingClientRect().height")
            assert first_reserved >= first_height - 1, {
                "mounted": first_height,
                "unmounted": first_reserved,
            }
            expect(first.get_by_label("Interactive panel summary", exact=True)).to_contain_text(
                seeded_names[0]
            )
            # Wheel input over a mounted panel still reaches the transcript.
            last_valid = page.locator(PANEL).last
            show_panel(page, panel_count - 1, output, browser_diagnostics)
            box = last_valid.bounding_box()
            before_wheel = transcript_viewport(page).evaluate("element => element.scrollTop")
            page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
            for _ in range(10):
                page.mouse.wheel(0, -400)
                page.wait_for_timeout(50)
            page.wait_for_timeout(400)
            after_wheel = transcript_viewport(page).evaluate("element => element.scrollTop")
            assert after_wheel < before_wheel, {"before": before_wheel, "after": after_wheel}
            scroll_transcript(page, "top")
            frame = show_panel(page, 0, output, browser_diagnostics)
            assert chosen(frame, "Filter Projects by status") == "active"
            assert chosen(frame, "Sort Projects") == "Status"
            expect(frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)).to_be_checked()
            remount = page.evaluate(
                """() => (window.__openuiTestMessages ?? [])
                  .filter(entry => entry.data?.__openuiTestDiagnostic?.type === 'mountReceived')
                  .map(entry => entry.data.__openuiTestDiagnostic.panelId)"""
            )
            assert remount.count(panel["panelId"]) >= 2, remount
            page.screenshot(path=str(output / "long-transcript-top.png"), full_page=True)
            report["checks"]["longTranscriptRenderers"] = {
                "passed": True,
                "messages": message_count,
                "panels": panel_count,
                "fillerTurns": filler_turns,
                "seconds": round(time.monotonic() - transcript_started, 3),
                "viewportHeight": viewport_height,
                "minPanelHeight": panel_height,
                "rendererCap": renderer_cap,
                "mountedRendererSamples": samples,
                "unmountedPanelKeepsHeight": {"mounted": first_height, "unmounted": first_reserved},
                "remountRestoredSavedState": True,
                "wheelOverPanelScrollsTranscript": {"before": before_wheel, "after": after_wheel},
            }

            # Place both clients on the same saved version of the first panel.
            page.set_viewport_size({"width": 1280, "height": 850})
            context2 = browser.new_context(
                viewport={"width": 1280, "height": 850},
                storage_state=browser_session_storage(context, base),
            )
            context2.add_init_script(
                """window.__openuiTestMount = null;
                window.__openuiTestMessages = [];
                window.addEventListener('message', event => {
                  if (event.source === window.parent && event.data?.panel) {
                    window.__openuiTestMount = event.data;
                    if (window.parent !== window)
                      window.parent.postMessage({__openuiTestDiagnostic: {
                        type: 'mountReceived', eventOrigin: event.origin,
                        panelId: event.data.panel.panelId,
                        generationId: event.data.generationId,
                        iframeOrigin: location.origin,
                        cryptoSubtleAvailable: Boolean(globalThis.crypto?.subtle)
                      }}, '*');
                  }
                  if (event.data?.__openuiTestDiagnostic || event.data?.protocolVersion === 1) {
                    const sourceIsPanelFrame = [...document.querySelectorAll('iframe')]
                      .some(frame => frame.contentWindow === event.source);
                    window.__openuiTestMessages.push({
                      type: 'message', eventOrigin: event.origin, sourceIsPanelFrame,
                      data: event.data
                    });
                  }
                });"""
            )
            page2 = context2.new_page()
            page2_records, page2_errors, page2_actions, page2_conflicts, page2_diagnostics = [], [], [], [], []
            attach_browser_observers(
                page2, page2_records, page2_errors, page2_actions, page2_conflicts, page2_diagnostics
            )
            page2.goto(base + "/chat", wait_until="domcontentloaded")
            wait_chat(page2)
            expect(page2.locator(PANEL)).to_have_count(panel_count, timeout=30_000)
            scroll_transcript(page2, "top")
            frame2 = show_panel(page2, 0, output, page2_diagnostics)
            assert chosen(frame2, "Filter Projects by status") == "active"
            assert chosen(frame2, "Sort Projects") == "Status"
            expect(frame2.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)).to_be_checked()

            choose(frame, "Filter Projects by status", "All statuses")
            newest = wait_panel_values(
                page,
                meta,
                {"filter": "all", "sort": "status", "reviewed": True},
                output,
                browser_diagnostics,
            )
            assert newest["version"] > state_after_restart["body"]["version"]
            # click, not uncheck: the 409 reload re-ticks the box, which uncheck reports as failure.
            # Retry: panels below can still settle their heights and move the box mid-click.
            reviewed2 = frame2.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)
            for _ in range(5):
                reviewed2.scroll_into_view_if_needed()
                reviewed2.click()
                if reviewed2.get_attribute("aria-checked") == "false" or page2_conflicts:
                    break
                page2.wait_for_timeout(300)
            expect(
                panel_section(page2, 0).get_by_text(
                    "This panel changed in another window. Loaded its saved state.",
                    exact=True,
                )
            ).to_be_visible(timeout=15_000)
            expect(frame2.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)).to_be_checked()
            assert chosen(frame2, "Filter Projects by status") == "All statuses"
            conflict_state = read_panel_state(page2, meta)
            assert conflict_state["body"]["version"] == newest["version"]
            assert conflict_state["body"]["values"] == {
                "filter": "all",
                "sort": "status",
                "reviewed": True,
            }, conflict_state
            assert page2_conflicts, "Second client did not encounter a real HTTP 409 state conflict"
            page.screenshot(path=str(output / "two-client-conflict.png"), full_page=True)
            report["checks"]["twoClientConflict"] = {
                "passed": True,
                "http409Observed": True,
                "savedVersion": conflict_state["body"]["version"],
                "newerValuesPreserved": conflict_state["body"]["values"],
                "noticeVisible": True,
            }

            action_path = (
                f"/api/conversations/desktop/messages/{quote(meta['messageId'], safe='')}"
                f"/panels/{quote(panel['panelId'], safe='')}/actions"
            )
            invalid_action = page2.evaluate(
                authenticated_probe("""async ({path, sourceHash}) => {
                  const response = await fetch(path, {
                    method: 'POST', headers: {'Content-Type':'application/json'},
                    body: JSON.stringify({sourceHash, actionId:'projects:not-admitted'})
                  });
                  return response.status;
                }"""),
                {"path": action_path, "sourceHash": panel["sourceHash"]},
            )
            assert invalid_action == 404, f"Unknown action was not rejected: HTTP {invalid_action}"
            url_before_forgery = page2.url
            action_requests_before_forgery = len(page2_actions)
            bridge_generations = """() => {
              const entries = window.__openuiTestMessages ?? [];
              return {
                ready: entries.filter(entry => entry.data?.type === 'ready').map(entry => entry.data.generationId),
                mountReceived: entries
                  .filter(entry => entry.data?.__openuiTestDiagnostic?.type === 'mountReceived')
                  .map(entry => entry.data.__openuiTestDiagnostic.generationId),
              };
            }"""
            generations_before_forgery = page2.evaluate(bridge_generations)
            frames_before_forgery = mounted_frames(page2)
            mount = frame2.locator("body").evaluate(
                """async () => {
                  for (let i = 0; i < 100 && !window.__openuiTestMount; i++)
                    await new Promise(resolve => setTimeout(resolve, 50));
                  const mount = window.__openuiTestMount;
                  if (!mount) return {missing: true, readyState: document.readyState,
                    text: document.body.innerText.slice(0, 200)};
                  parent.postMessage({
                    protocolVersion:1, panelId:mount.panel.panelId,
                    generationId:mount.generationId, eventId:1000000,
                    type:'openEntity', body:{actionId:'projects:not-admitted'}
                  }, '*');
                  await new Promise(requestAnimationFrame);
                  await new Promise(requestAnimationFrame);
                  return {panelId:mount.panel.panelId, origin:self.origin,
                    generationId:mount.generationId};
                }"""
            )
            report["diagnostics"] = {
                "secondClientBridge": {
                    "beforeForgery": generations_before_forgery,
                    "afterForgery": page2.evaluate(bridge_generations),
                    "mountedFramesBeforeForgery": frames_before_forgery,
                    "frameMount": mount,
                }
            }
            assert not mount.get("missing"), report["diagnostics"]
            assert mount["panelId"] == panel["panelId"]
            assert mount["origin"] == "null"
            assert len(page2_actions) == action_requests_before_forgery, page2_actions
            assert page2.url == url_before_forgery, page2.url
            assert "/chat" in page2.url
            report["checks"]["admittedActionBoundary"] = {
                "passed": True,
                "unknownActionHttpStatus": invalid_action,
                "forgedHostEventSent": True,
                "forgedEventTriggeredActionRequest": False,
                "navigationUnchanged": True,
            }

            # Short mobile viewport: the inline panel fits the transcript width.
            page.set_viewport_size({"width": 390, "height": 560})
            scroll_transcript(page, "top")
            mobile_frame = show_panel(page, 0, output, browser_diagnostics)
            mobile_long_row = assert_long_label_row_fits(
                mobile_frame, long_label, long_status
            )
            page.screenshot(
                path=str(output / "mobile-long-label-row.png"), full_page=True
            )
            mobile_frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True).scroll_into_view_if_needed()
            no_page_overflow = page.evaluate(
                "document.documentElement.scrollWidth <= window.innerWidth"
            )
            mobile_frame_handle = first.locator(FRAME).element_handle()
            mobile_content_frame = mobile_frame_handle.content_frame() if mobile_frame_handle else None
            assert mobile_content_frame is not None
            no_panel_overflow = mobile_content_frame.evaluate(
                "document.documentElement.scrollWidth <= document.documentElement.clientWidth"
            )
            panel_fits = first.evaluate(
                "element => element.getBoundingClientRect().right <= window.innerWidth"
            )
            assert no_page_overflow, "Inline panel caused horizontal page overflow"
            assert no_panel_overflow, "Panel document caused horizontal overflow"
            assert panel_fits, "Inline panel is wider than the mobile viewport"
            page.screenshot(path=str(output / "mobile-panel.png"), full_page=True)
            report["checks"]["mobileInline"] = {
                "passed": True,
                "viewport": {"width": 390, "height": 560},
                "noPageHorizontalOverflow": no_page_overflow,
                "noPanelHorizontalOverflow": no_panel_overflow,
                "panelWithinViewport": panel_fits,
            }
            report["checks"]["longLabelColumns"] = {
                "passed": True,
                "label": long_label,
                "desktop": desktop_long_row,
                "mobile": mobile_long_row,
                "statusAndActionWithinTableViewport": True,
                "horizontalTableScrollingRequired": False,
            }

            # The valid project row's server response is the prerequisite for host navigation.
            page.set_viewport_size({"width": 1280, "height": 850})
            before_action_count = len(action_requests)
            scroll_transcript(page, "top")
            frame = show_panel(page, 0, output, browser_diagnostics)
            project = next(project for project in seeded if project["name"] == "Alpha OpenUI Fixture")
            with page.expect_response(
                lambda response: response.request.method == "POST"
                and "/panels/" in response.url
                and response.url.endswith("/actions"),
                timeout=15_000,
            ) as response_info:
                frame.get_by_role("button", name="Open Alpha OpenUI Fixture").click()
            accepted = response_info.value
            assert accepted.status == 200, f"Admitted action returned HTTP {accepted.status}"
            accepted_body = accepted.json()
            assert accepted_body == {
                "kind": "openEntity",
                "entityType": "project",
                "entityId": project["id"],
            }, accepted_body
            page.wait_for_function(
                "projectId => (location.pathname + location.search).includes('/projects/' + projectId)",
                arg=project["id"],
                timeout=15_000,
            )
            assert len(action_requests) == before_action_count + 1, action_requests
            page.screenshot(path=str(output / "admitted-project-navigation.png"), full_page=True)
            report["checks"]["admittedProjectNavigation"] = {
                "passed": True,
                "acceptedResponse": accepted_body,
                "navigationAfterHttp200": True,
            }

            browser_errors.extend(page2_errors)
            assert browser_errors == [], browser_errors
            all_panel_requests = openui_frame_requests(browser_records)
            forbidden = [
                request
                for request in all_panel_requests
                if "/api/" in request["url"]
                or not (
                    request["url"].startswith(base + "/openui/")
                    or request["url"].startswith("blob:null/")
                )
            ]
            assert not forbidden, forbidden
            report["checks"]["browserRuntime"] = {
                "passed": True,
                "browserVersion": browser.version,
                "pageErrors": browser_errors,
                "diagnostics": browser_diagnostics,
                "panelAssetRequests": all_panel_requests,
            }
            context2.close()
            context.close()
            browser.close()
            browser = None

        with upstream.lock:
            report["provider"] = {
                "completionCalls": upstream.calls,
                "openuiProposals": upstream.proposals,
                "unexpectedRequests": upstream.unhandled,
            }
            filler = report["checks"]["longTranscriptRenderers"]["fillerTurns"]
            assert len(upstream.proposals) == 1 + len(INVALID_SOURCES) + filler, upstream.proposals
            assert not upstream.unhandled, upstream.unhandled

        report["status"] = "passed"
    except Exception as error:
        report["status"] = "failed"
        report["failure"] = {"type": type(error).__name__, "message": str(error)}
        report["traceback"] = traceback.format_exc()
        if browser is not None:
            try:
                for page in browser.contexts[0].pages:
                    name = f"failure-{len(list(output.glob('failure-*.png')))}.png"
                    page.screenshot(path=str(output / name), full_page=True)
            except Exception:
                pass
    finally:
        keep_processes = args.keep_runtime and report["status"] == "passed"
        if browser is not None:
            try:
                browser.close()
            except Exception:
                pass
        if not keep_processes:
            for name in ["gateway", "backend"]:
                stop_process(processes.get(name))
        if upstream is not None:
            upstream.shutdown()
            upstream.server_close()
            if getattr(upstream, "log", None):
                upstream.log.close()
        for log in [gateway_log, backend_log]:
            if log:
                log.close()
        if temporary is not None:
            if keep_processes:
                report.setdefault("runtime", {})["home"] = str(kept_home)
                report["runtime"]["cleanup"] = "retained for manual inspection"
                temporary._finalizer.detach()
            else:
                temporary.cleanup()
                if "runtime" in report:
                    report["runtime"]["cleanup"] = "temporary home removed"
        report["finishedAt"] = datetime.now(timezone.utc).isoformat()
        (output / "results.json").write_text(json.dumps(report, indent=2) + "\n")

    print(json.dumps({"status": report["status"], "output": str(output), "checks": report["checks"]}, indent=2))
    if report["status"] != "passed":
        print(report.get("traceback", report.get("failure")), file=sys.stderr)
        raise SystemExit(1)


if __name__ == "__main__":
    main()
