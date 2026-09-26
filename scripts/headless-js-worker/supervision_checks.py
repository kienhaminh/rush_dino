"""Process-level regressions for H01 supervisor cleanup and responsiveness."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import selectors
import shlex
import signal
import subprocess
import sys
import tempfile
import time
from urllib.request import Request, urlopen


def cancellation(root, binary, during_setup=False):
    with tempfile.TemporaryDirectory(prefix="rd-h01-cancel-") as directory:
        fixture = Path(directory)
        pid_file = fixture / "worker.pid"
        wrapper = fixture / "worker.sh"
        wrapper.write_text(f"#!/bin/sh\necho $$ > {shlex.quote(str(pid_file))}\nexec {shlex.quote(str(binary))}\n")
        wrapper.chmod(0o700)
        runner = "import sys,time; from pathlib import Path; sys.path.insert(0,sys.argv[1]); import probe; probe.BINARY=Path(sys.argv[2]); "
        if during_setup:
            runner += "original=probe.os.set_blocking; probe.os.set_blocking=lambda *args: (time.sleep(.5),original(*args)); "
        runner += "probe.exercise('while(true){}',cpu=10000,wall=12)"
        parent = subprocess.Popen([sys.executable, "-c", runner, str(root), str(wrapper)],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        pid = None
        stopped = False
        try:
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                if pid_file.exists() and pid_file.read_text().strip():
                    pid = int(pid_file.read_text())
                    break
                time.sleep(.01)
            if pid is not None:
                parent.terminate()
                parent.wait(timeout=2)
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    stopped = True
            return {"name": "supervisor_sigterm_during_setup" if during_setup else "supervisor_sigterm_reaps_worker", "passed": stopped,
                    "parentExit": parent.poll(), "workerReaped": stopped}
        finally:
            if parent.poll() is None:
                parent.kill()
                parent.wait(timeout=2)
            if pid is not None and not stopped:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass


def server_responsiveness(binary):
    with tempfile.TemporaryDirectory(prefix="rd-h01-server-") as directory:
        server = subprocess.Popen([str(binary), "--serve"], stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, cwd=directory,
                                  env={"HOME": directory, "RUSHDINO_HOME": directory})
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(server.stdout, selectors.EVENT_READ)
                if not selector.select(5):
                    raise RuntimeError("server startup deadline")
            address = json.loads(server.stdout.readline())["address"]
            base = "http://" + address
            def health():
                start = time.monotonic()
                with urlopen(base + "/health", timeout=.5) as response:
                    if response.read() != b"ok":
                        raise RuntimeError("invalid health response")
                return round((time.monotonic() - start) * 1000, 2)
            def execute(source):
                request = Request(base + "/execute", json.dumps({"source": source}).encode(),
                                  {"Content-Type": "application/json"})
                with urlopen(request, timeout=4) as response:
                    return json.load(response)
            latencies = []
            with ThreadPoolExecutor(max_workers=1) as pool:
                running = pool.submit(execute, "while(true){}")
                while not running.done():
                    latencies.append(health())
                    time.sleep(.02)
                loop = running.result()
                unresolved = execute("await new Promise(() => {});")
                heap = execute("let a=[]; while(true) a.push(new Array(100000).fill(123));")
                stack = execute("function f(){return f()+1;} f();")
                healthy_after = health()
                fresh = execute("rd.emit('alive');")
            def failed(outcome):
                events = [json.loads(line) for line in outcome.get("output", "").splitlines()]
                return outcome.get("exitCode") != 0 or any(event.get("failed") is True for event in events)
            passed = (len(latencies) >= 3 and max(latencies) < 500
                      and loop.get("exitCode") != 0 and loop["reaped"]
                      and unresolved.get("error") == "wall_deadline" and unresolved["reaped"]
                      and heap["reaped"] and failed(heap) and stack["reaped"] and failed(stack)
                      and fresh.get("exitCode") == 0)
            return {"name": "axum_supervisor_responsive", "passed": passed,
                    "healthSamplesMs": latencies, "healthAfterMs": healthy_after,
                    "loop": loop, "unresolved": unresolved, "heap": heap, "stack": stack,
                    "fresh": fresh}
        finally:
            server.kill()
            server.wait(timeout=2)
            server.stdout.close()
            server.stderr.close()
