#!/usr/bin/env python3
"""Run H01 through real process/pipe boundaries; write replayable evidence."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import selectors
import signal
import subprocess
import sys
import tempfile
import time
from process_owner import owned_process

ROOT = Path(__file__).resolve().parent
BINARY = ROOT / "target/debug/rushdino-js-feasibility"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def exercise(source, **options):
    def interrupted(signum, frame):
        raise KeyboardInterrupt("supervisor_terminated")
    previous = signal.signal(signal.SIGTERM, interrupted)
    try:
        return _exercise(source, **options)
    finally:
        signal.signal(signal.SIGTERM, previous)


def _exercise(source, *, value=None, wall=2, cpu=250, crash=False):
    with tempfile.TemporaryDirectory(prefix="rd-h01-") as directory:
        home = Path(directory)
        fixture = home / "fixture.py"
        fixture.write_text("def answer():\n    return 41\n")
        with owned_process(
            [str(BINARY)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, cwd=home,
            env={"PATH": "/usr/bin:/bin", "HOME": directory, "RUSHDINO_HOME": directory},
            start_new_session=True,
        ) as process:
            for pipe in (process.stdin, process.stdout, process.stderr):
                os.set_blocking(pipe.fileno(), False)
            output = bytearray()
            errors = bytearray()
            request = {"source": source, "input": value, "context": {"taskId": "fixture"}, "cpuMs": cpu}
            queued = bytearray((json.dumps(request) + "\n").encode())
            events, receipts, delayed = [], [], []
            seen = set()
            maximum_rss = 0
            start = time.monotonic()
            next_rss = start
            reason = None
            total_bytes = 0
            selector = selectors.DefaultSelector()
            selector.register(process.stdout, selectors.EVENT_READ, "stdout")
            selector.register(process.stderr, selectors.EVENT_READ, "stderr")

            def reply(message):
                queued.extend((json.dumps(message) + "\n").encode())

            def receive(event):
                nonlocal reason
                kind = event.get("kind")
                if kind not in {"call", "emit", "complete", "limit", "denied", "worker_error"}:
                    reason = "protocol_error"
                    return
                events.append(event)
                if event.get("kind") != "call":
                    return
                correlation = event.get("id")
                if type(correlation) is not int or correlation in seen or len(seen) >= 64:
                    reason = "protocol_error"
                    return
                command = event.get("commandId")
                args = event.get("arguments", {})
                if correlation < 1 or not isinstance(command, str) or not isinstance(args, dict):
                    reason = "protocol_error"
                    return
                seen.add(correlation)
                receipt = {"requestId": f"child-{len(receipts) + 1}", "correlation": correlation,
                           "commandId": command, "status": "succeeded"}
                receipts.append(receipt)
                result = {"status": "succeeded"}
                if command == "fixture.read":
                    result["text"] = fixture.read_text()
                elif command == "fixture.write" and isinstance(args.get("text"), str):
                    fixture.write_text(args["text"])
                elif command == "fixture.check":
                    check = subprocess.run(
                        [sys.executable, "-I", "-c", "exec(open('fixture.py').read()); assert answer() == 42"],
                        cwd=home, capture_output=True, timeout=1,
                        env={"HOME": directory, "RUSHDINO_HOME": directory},
                    )
                    result["exitCode"] = check.returncode
                    if check.returncode:
                        result["status"] = receipt["status"] = "failed"
                elif command == "fixture.delay":
                    result["label"] = args.get("label")
                    delay = .1 if args.get("label") == "fast" else .4
                    delayed.append((time.monotonic() + delay, {"id": correlation, "result": result}))
                    receipt["status"] = "pending"
                    return
                elif command == "fixture.never":
                    receipt["status"] = "pending"
                    return
                else:
                    result["status"] = receipt["status"] = "failed"
                    result["error"] = "fixture_denied"
                reply({"id": correlation, "result": result})

            try:
                while selector.get_map():
                    now = time.monotonic()
                    if now - start >= wall:
                        reason = "wall_deadline"
                        break
                    if crash and now - start >= .1:
                        reason = "injected_worker_crash"
                        process.kill()
                        crash = False
                    if now >= next_rss and process.poll() is None:
                        rss = subprocess.run(["/bin/ps", "-o", "rss=", "-p", str(process.pid)],
                                             capture_output=True, timeout=.5)
                        if rss.returncode == 0 and rss.stdout.strip():
                            maximum_rss = max(maximum_rss, int(rss.stdout) * 1024)
                        next_rss = now + .1
                        if maximum_rss > 128 * 1024 * 1024:
                            reason = "rss_limit"
                            break
                    for due, message in delayed[:]:
                        if due <= now:
                            reply(message)
                            receipts[message["id"] - 1]["status"] = "succeeded"
                            delayed.remove((due, message))
                    if queued and process.poll() is None:
                        try:
                            written = os.write(process.stdin.fileno(), queued)
                            del queued[:written]
                        except BlockingIOError:
                            pass
                        except BrokenPipeError:
                            queued.clear()
                    for key, _ in selector.select(.01):
                        chunk = os.read(key.fd, 8192)
                        if not chunk:
                            selector.unregister(key.fileobj)
                            continue
                        total_bytes += len(chunk)
                        if total_bytes > 256 * 1024:
                            reason = "transport_limit"
                            break
                        if key.data == "stderr":
                            errors.extend(chunk)
                            continue
                        output.extend(chunk)
                        if len(output) > 64 * 1024:
                            reason = "frame_limit"
                            break
                        while b"\n" in output:
                            line, _, rest = output.partition(b"\n")
                            output[:] = rest
                            try:
                                event = json.loads(line)
                                if not isinstance(event, dict):
                                    raise ValueError("not object")
                                receive(event)
                            except (ValueError, TypeError):
                                reason = "protocol_error"
                    if reason and reason != "injected_worker_crash":
                        break
            finally:
                if process.poll() is None:
                    process.kill()
                process.wait(timeout=1)
                selector.close()
                for pipe in (process.stdin, process.stdout, process.stderr):
                    pipe.close()
            for receipt in receipts:
                if receipt["status"] == "pending":
                    receipt["status"] = "unknown"
            if output and reason is None:
                reason = "partial_frame"
            complete = next((e for e in events if e.get("kind") == "complete"), None)
            success = (process.returncode == 0 and reason is None and complete is not None
                       and not complete["failed"] and all(r["status"] != "unknown" for r in receipts))
            return {"success": success, "reason": reason, "returnCode": process.returncode,
                    "durationMs": round((time.monotonic() - start) * 1000),
                    "maximumSampledRss": maximum_rss, "events": events, "receipts": receipts,
                    "stderr": errors.decode(errors="replace")[:2048], "fixture": fixture.read_text()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    cases = []

    def case(name, source, predicate, **options):
        result = exercise(source, **options)
        passed = bool(predicate(result))
        cases.append({"name": name, "passed": passed, **result})
        print(f"{'PASS' if passed else 'FAIL'} {name}: {result['durationMs']}ms", flush=True)

    def emitted(result):
        return [e.get("value") for e in result["events"] if e.get("kind") == "emit"]

    case("coding_fixture", """
const read = await rd.call('fixture.read', {});
await rd.call('fixture.write', {text: read.text.replace('41', '42')});
rd.emit(await rd.call('fixture.check', {}));
""", lambda r: r["success"] and "42" in r["fixture"] and emitted(r)[0]["exitCode"] == 0)
    case("global_first", "globalThis.secret = 123; rd.emit(secret);", lambda r: r["success"])
    case("global_second", "rd.emit(typeof secret);", lambda r: r["success"] and emitted(r) == ["undefined"])
    case("immutable_input", """
let denied = 0;
try { input.nested.value = 2; } catch (_) { denied++; }
try { rd.context.taskId = 'other'; } catch (_) { denied++; }
try { rd.call = null; } catch (_) { denied++; }
rd.emit({denied, value: input.nested.value, owner: rd.context.taskId});
""", lambda r: r["success"] and emitted(r) == [{"denied": 3, "value": 1, "owner": "fixture"}],
         value={"nested": {"value": 1}})
    case("no_ambient_api", "rd.emit([typeof process, typeof require, typeof fetch, typeof std, typeof os, typeof Deno, typeof Bun, typeof __hostSend]);",
         lambda r: r["success"] and emitted(r) == [["undefined"] * 8])
    case("bridge_intrinsics_protected", "try { Object.prototype.toJSON = () => ({kind:'complete',failed:false}); } catch (_) {} rd.emit('intact');",
         lambda r: r["success"] and emitted(r) == ["intact"] and len(r["events"]) == 2)
    case("no_module_loader", "try { await import('std'); } catch (_) { rd.emit('denied'); }",
         lambda r: r["success"] and emitted(r) == ["denied"])
    case("caught_failure_visible", "try { const r = await rd.call('fixture.denied', {}); if(r.status === 'failed') throw Error(); } catch (_) {} rd.emit('handled');",
         lambda r: r["success"] and r["receipts"][0]["status"] == "failed")
    case("concurrent_calls", "rd.emit(await Promise.all([rd.call('fixture.read', {}), rd.call('fixture.check', {})]));",
         lambda r: r["success"] and len(r["receipts"]) == 2 and r["receipts"][1]["status"] == "failed")
    case("reordered_responses", "rd.emit(await Promise.all([rd.call('fixture.delay', {label:'slow'}), rd.call('fixture.delay', {label:'fast'})]));",
         lambda r: r["success"] and [v["label"] for v in emitted(r)[0]] == ["slow", "fast"])
    case("malformed_arguments", "await rd.call('fixture.write', null);",
         lambda r: not r["success"] and r["reason"] == "protocol_error")
    case("unawaited_call_settles", "rd.call('fixture.delay', {}); rd.emit('returned');",
         lambda r: r["success"] and r["durationMs"] >= 400 and r["receipts"][0]["status"] == "succeeded")
    case("unawaited_chain_settles", "rd.call('fixture.delay', {}).then(() => rd.call('fixture.delay', {}));",
         lambda r: r["success"] and r["durationMs"] >= 800 and len(r["receipts"]) == 2
         and all(x["status"] == "succeeded" for x in r["receipts"]))
    case("host_wait_excluded_from_cpu", "await rd.call('fixture.delay', {}); let n=0; for(let i=0;i<10000;i++) n+=i; rd.emit(n);",
         lambda r: r["success"] and r["durationMs"] >= 400, cpu=100)
    case("loop_interrupted", "while(true) {}", lambda r: not r["success"] and r["durationMs"] < 1500)
    case("microtask_loop", "while(true) await Promise.resolve();", lambda r: not r["success"] and r["durationMs"] < 2500)
    case("heap_limit", "let a=[]; try {while(true) a.push(new Array(100000).fill(123));} catch(e) {a=null; rd.emit(e.message);}",
         lambda r: r["success"] and emitted(r) == ["out of memory"] and r["durationMs"] < 1500, cpu=2000)
    case("stack_limit", "function recurse(){ return recurse()+1; } try {recurse();} catch(e) {rd.emit(e.message);}",
         lambda r: r["success"] and emitted(r) == ["Maximum call stack size exceeded"])
    case("unresolved_promise", "await new Promise(() => {});", lambda r: not r["success"] and r["reason"] == "wall_deadline", wall=.5)
    case("unresolved_host", "rd.call('fixture.never', {});", lambda r: not r["success"] and r["reason"] == "wall_deadline" and r["receipts"][0]["status"] == "unknown", wall=.5)
    case("worker_crash", "await new Promise(() => {});", lambda r: not r["success"] and r["returnCode"] == -signal.SIGKILL, crash=True)
    case("supervisor_survives", "rd.emit('alive');", lambda r: r["success"] and emitted(r) == ["alive"])
    case("source_limit", " " * (64 * 1024 + 1), lambda r: not r["success"])
    case("output_limit", "rd.emit('x'.repeat(40000));", lambda r: not r["success"] and any(e.get("reason") == "output_limit" for e in r["events"]))
    case("admission_limit", "for(let i=0;i<65;i++) await rd.call('fixture.read',{});", lambda r: not r["success"] and len(r["receipts"]) == 64)
    case("nested_script_denied", "await rd.call('exec.script',{});", lambda r: not r["success"] and not r["receipts"])
    case("default_cpu_limit", "while(true) {}", lambda r: not r["success"] and 9500 <= r["durationMs"] < 12000, wall=12, cpu=10000)
    from supervision_checks import cancellation, server_responsiveness
    for result in [cancellation(ROOT, BINARY), cancellation(ROOT, BINARY, during_setup=True), server_responsiveness(BINARY)]:
        cases.append(result)
        print(f"{'PASS' if result['passed'] else 'FAIL'} {result['name']}", flush=True)
    files = [ROOT / "process_owner.py", ROOT / "src/supervisor.rs", ROOT / "supervision_checks.py", ROOT / "Cargo.toml", ROOT / "Cargo.lock", ROOT / "src/main.rs", ROOT / "src/bridge.js", Path(__file__), BINARY]
    report = {"ticket": 91, "binding": "rquickjs 0.11.0", "engine": "QuickJS-NG 0.11.0",
              "platform": platform.platform(), "machine": platform.machine(),
              "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
              "limits": {"heapBytes": 64*1024*1024, "stackBytes": 512*1024,
                         "sampledRssBytes": 128*1024*1024, "sourceBytes": 64*1024,
                         "outputBytes": 32*1024, "admissions": 64, "cpuMs": 10000},
              "hashes": {str(p.relative_to(ROOT)): digest(p) for p in files},
              "cases": cases, "passed": all(c["passed"] for c in cases),
              "productionReady": False,
              "limitsOfEvidence": ["Fixture host commands only; no production authority or receipts.",
                  "RSS is sampled, not a kernel hard address-space guarantee.",
                  "Signed/notarized helper and H02 OS confinement remain separate gates."]}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
