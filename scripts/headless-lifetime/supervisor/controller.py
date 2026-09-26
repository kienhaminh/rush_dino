#!/usr/bin/env python3
"""Server stand-in for S03: ledger, launch transaction, heartbeat and recovery.

Reads one JSON command per stdin line and writes one JSON result per stdout line.
"""

import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from protocol import FrameError, atomic_json, canonical, fault, request

HEARTBEAT_SECONDS = 2.0
PROTOCOL = 1
HERE = Path(__file__).resolve().parent


class Unavailable(Exception):
    pass


def check_host():
    reported = os.environ.get("RUSHDINO_S04_HOST_OVERRIDE") or f"{platform.mac_ver()[0]}/{platform.machine()}"
    version, _, machine = reported.partition("/")
    if version.split(".")[0] != "26" or machine != "arm64":
        raise Unavailable(f"unsupported-host: {reported}")
    return reported


def verify_helper(package):
    helper = package["helper"]
    path = Path(helper["path"])
    if not path.is_absolute() or not path.is_file():
        raise Unavailable("helper-missing")
    check = subprocess.run(["/usr/bin/codesign", "--verify", "--strict", f"-R={helper['requirement']}", str(path)],
                           capture_output=True, text=True)
    if check.returncode:
        raise Unavailable("helper-signature: " + check.stderr.strip()[:200])
    info = subprocess.run(["/usr/bin/codesign", "-dvvv", str(path)], capture_output=True, text=True).stderr
    cdhash = next((l.split("=", 1)[1] for l in info.splitlines() if l.startswith("CDHash=")), None)
    if cdhash != helper["cdhash"]:
        raise Unavailable("helper-cdhash")
    return {"path": str(path), "cdhash": cdhash}


class Controller:
    def __init__(self, home, task, scan, actor, package=None):
        self.home, self.task, self.scan, self.actor = Path(home), task, scan, actor
        self.package = json.loads(Path(package).read_text()) if package else None
        self.verified = None
        self.key = (self.home / "supervisor.key").read_bytes()
        self.socket = self.home / "control.sock"
        self.ledger_path = self.home / "ledger.json"
        self.ledger = json.loads(self.ledger_path.read_text()) if self.ledger_path.exists() else {
            "server_gen": 0, "requests": {}, "cancels": {}}
        self.lock = threading.RLock()
        self.ledger["server_gen"] += 1
        self.persist()
        self.gen = self.ledger["server_gen"]
        self.supervisor_spawned = self.ensure_supervisor()
        self.hello = self.call("hello", server_gen=self.gen)
        if self.hello.get("protocol") != PROTOCOL:
            raise Unavailable(f"protocol-mismatch: {self.hello.get('protocol')}")
        threading.Thread(target=self.heartbeat, daemon=True).start()
        self.reconciled = self.reconcile()

    def persist(self):
        with self.lock:
            atomic_json(self.ledger_path, self.ledger)

    def call(self, kind, timeout=10.0, **fields):
        return request(self.socket, self.key, {"type": kind, "task": self.task, "server_gen": self.gen, **fields},
                       timeout)

    def ensure_supervisor(self):
        self.host = check_host()
        try:
            request(self.socket, self.key, {"type": "probe", "task": self.task}, 2.0)
            return None
        except (OSError, FrameError):
            pass
        if self.package:
            self.verified = verify_helper(self.package)
            argv = [self.verified["path"], "--home", str(self.home), "--task", self.task,
                    "--scan", self.package["scan"]["path"], "--actor", self.package["actor"]["path"],
                    "--scan-sha256", self.package["scan"]["sha256"]]
        else:
            argv = [sys.executable, str(HERE / "supervisor.py"), "--home", str(self.home), "--task",
                    self.task, "--scan", str(self.scan), "--actor", str(self.actor)]
        log = open(self.home / f"supervisor-{self.gen}.log", "a")
        proc = subprocess.Popen(argv,
                                stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True,
                                close_fds=True)
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            try:
                request(self.socket, self.key, {"type": "probe", "task": self.task}, 1.0)
                return proc.pid
            except (OSError, FrameError):
                if proc.poll() is not None:
                    raise RuntimeError("supervisor exited during startup")
                time.sleep(0.05)
        raise RuntimeError("supervisor did not become ready")

    def heartbeat(self):
        while True:
            time.sleep(HEARTBEAT_SECONDS)
            try:
                self.call("heartbeat", timeout=2.0)
            except (OSError, FrameError):
                pass

    def reconcile(self):
        results = {}
        for req, entry in list(self.ledger["requests"].items()):
            if entry["state"] == "intent":
                answer = self.call("recovery_query", request=req)
                if answer["state"] in ("not_started", "unknown"):
                    entry["state"] = answer["state"]
                else:
                    entry.update(state="launched", receipt=answer["receipt"])
                results[req] = entry["state"]
        self.persist()
        for req, reason in list(self.ledger["cancels"].items()):
            results[req + ":cancel"] = self.stop(req, reason)
        return results

    def launch(self, req, payload, mode, deadline_s):
        digest = hashlib.sha256(canonical(payload)).hexdigest()
        with self.lock:
            entry = self.ledger["requests"].get(req)
            if entry and entry["digest"] != digest:
                return {"error": "conflict"}
            if entry and entry["state"] == "launched":
                return {"receipt": entry["receipt"], "duplicate": True}
            if entry and entry["state"] != "not_started":
                return {"state": entry["state"], "error": "uncertain" if entry["state"] == "unknown" else None}
            fault(self.home, "controller-before-intent")
            self.ledger["requests"][req] = {"digest": digest, "state": "intent", "receipt": None}
            self.persist()
            fault(self.home, "controller-after-intent")
        reply = self.call("start", request=req, digest=digest, mode=mode, deadline_s=deadline_s,
                          args=payload.get("args", []) if isinstance(payload, dict) else [])
        fault(self.home, "controller-after-reply")
        with self.lock:
            if reply.get("receipt"):
                self.ledger["requests"][req].update(state="launched", receipt=reply["receipt"])
                self.persist()
            elif reply.get("error") in ("journal_unavailable", "sandbox_unavailable", "fenced", "invalid-args"):
                self.ledger["requests"][req]["state"] = "not_started"
                self.persist()
        return reply

    def execution(self, req):
        entry = self.ledger["requests"].get(req) or {}
        return (entry.get("receipt") or {}).get("execution")

    def stop(self, req, reason):
        with self.lock:
            self.ledger["cancels"][req] = reason
            self.persist()
        eid = self.execution(req)
        if eid is None:
            return {"error": "no-receipt"}
        status = self.call("status", execution=eid)
        if "receipt" not in status:
            return status
        reply = self.call("stop", execution=eid, reason=reason, expected_version=status["receipt"]["version"])
        if reply.get("ok") or reply.get("receipt", {}).get("phase") in ("stopping", "stopped"):
            with self.lock:
                self.ledger["cancels"].pop(req, None)
                self.persist()
        return reply

    def dispatch(self, cmd):
        op = cmd["op"]
        if op == "launch":
            return self.launch(cmd["request"], cmd["payload"], cmd.get("mode", "chatty"), cmd.get("deadline_s", 20))
        if op == "launch_concurrent":
            with ThreadPoolExecutor(cmd["n"]) as pool:
                futures = [pool.submit(self.launch, cmd["request"], cmd["payload"], cmd.get("mode", "chatty"),
                                       cmd.get("deadline_s", 20)) for _ in range(cmd["n"])]
                return {"results": [f.result() for f in futures]}
        if op == "raw_concurrent":
            with ThreadPoolExecutor(cmd["n"]) as pool:
                futures = [pool.submit(self.call, cmd["type"], **cmd.get("fields", {})) for _ in range(cmd["n"])]
                return {"results": [f.result() for f in futures]}
        if op == "stop":
            return self.stop(cmd["request"], cmd.get("reason", "cancel"))
        if op == "status":
            return self.call("status", execution=self.execution(cmd["request"]))
        if op == "observe":
            return self.call("observe", execution=self.execution(cmd["request"]), limit=cmd.get("limit", 16384))
        if op == "input":
            return self.call("input", execution=self.execution(cmd["request"]), data=cmd["data"])
        if op == "fence":
            return self.call("fence", reason=cmd["reason"])
        if op == "raw":
            return self.call(cmd["type"], **cmd.get("fields", {}))
        if op == "info":
            return {"gen": self.gen, "hello": self.hello, "reconciled": self.reconciled, "verified": self.verified,
                    "supervisor_spawned": self.supervisor_spawned, "ledger": self.ledger, "pid": os.getpid()}
        return {"error": "unknown-op"}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--home", required=True)
    parser.add_argument("--task", required=True)
    parser.add_argument("--scan", required=True)
    parser.add_argument("--actor", required=True)
    parser.add_argument("--package-manifest")
    args = parser.parse_args()
    try:
        controller = Controller(args.home, args.task, args.scan, args.actor, args.package_manifest)
        print(json.dumps({"ready": True, "gen": controller.gen, "reconciled": controller.reconciled}), flush=True)
    except Unavailable as exc:
        print(json.dumps({"ready": False, "error": "sandbox_unavailable", "detail": str(exc)}), flush=True)
        return 1
    except Exception as exc:
        print(json.dumps({"ready": False, "error": repr(exc)}), flush=True)
        return 1
    for line in sys.stdin:
        try:
            result = controller.dispatch(json.loads(line))
        except Exception as exc:
            result = {"error": "exception", "detail": repr(exc)}
        print(json.dumps(result), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
