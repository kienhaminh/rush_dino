#!/usr/bin/env python3
"""Bounded separate-Supervisor prototype for S03 (one per task)."""

import argparse
import fcntl
import json
import os
import secrets
import signal
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "label"))
from gate2_support import profile  # noqa: E402
from protocol import (FrameError, Journal, JournalError, boot_id, continuous, fault, recv, seal,  # noqa: E402
                      send, verify)

HEARTBEAT_ABSENT_SECONDS = 6.0
MONITOR_SECONDS = 0.1
OUTPUT_CHUNK = 16384
ACTIVE = ("prepared", "launched", "running", "stopping")
TERMINAL = ("stopped", "exited", "unknown")


class Supervisor:
    def __init__(self, home, task, scan, actor):
        self.home, self.task, self.scan, self.actor = Path(home), task, scan, actor
        self.key = (self.home / "supervisor.key").read_bytes()
        self.lock_fd = os.open(self.home / "supervisor.lock", os.O_CREAT | os.O_RDWR, 0o600)
        fcntl.flock(self.lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.lock = threading.RLock()
        self.boot = boot_id()
        self.journal = Journal(self.home / "journal.jsonl", self.key)
        self.executions, self.requests, self.procs = {}, {}, {}
        self.server_gen, self.last_heartbeat, self.absent = 0, None, False
        self.fence, self.blocked, self.journal_failed = None, False, False
        self.rejections = []
        generation = 0
        for entry in self.journal.records:
            generation = max(generation, self.replay(entry["r"]))
        self.generation = generation + 1
        self.record("generation", sup_gen=self.generation, boot=self.boot, pid=os.getpid(),
                    journal_errors=self.journal.errors)
        self.recover()

    def replay(self, body):
        kind, ex = body["kind"], self.executions.get(body.get("execution"))
        if kind == "generation":
            return body["sup_gen"]
        if kind == "server":
            self.server_gen = body["server_gen"]
        elif kind == "fence":
            self.fence = body["reason"]
        elif kind == "blocked":
            self.blocked = True
        elif kind == "prepare":
            ex = {k: body[k] for k in ("execution", "request", "digest", "nonce", "label", "control", "t0",
                                       "deadline_continuous", "deadline_wall", "boot", "directory", "mode",
                                       "profile")}
            ex.update(phase="prepared", version=1, cursor=0, root_pid=None, reason=None, result=None)
            self.executions[ex["execution"]] = ex
            self.requests[ex["request"]] = ex["execution"]
        elif ex is not None and kind == "cursor":
            ex["cursor"] = body["offset"]
        elif ex is not None and kind in ("launch", "adopted", "stopping", "stopped", "exited", "unknown"):
            ex["phase"] = {"launch": "launched", "adopted": "running"}.get(kind, kind)
            ex["version"] += 1
            if kind == "launch":
                ex["root_pid"] = body["root_pid"]
            if kind == "stopping":
                ex["reason"] = body["reason"]
            if kind in ("stopped", "exited", "unknown"):
                ex["result"] = body.get("result", kind)
        return 0

    def record(self, kind, **fields):
        try:
            body = self.journal.append(kind, **fields)
        except JournalError:
            self.journal_failed = True
            raise
        self.replay(body)
        return body

    def log(self, event, **fields):
        print(json.dumps({"t": time.time(), "event": event, **fields}), file=sys.stderr, flush=True)

    def members(self, ex):
        out = subprocess.run([self.scan, ex["label"], ex["control"], "all"], capture_output=True, text=True,
                             timeout=10)
        if out.returncode:
            return None
        return [row for row in map(json.loads, out.stdout.splitlines()) if row.get("class") == "member"]

    def launcher_alive(self, ex):
        out = subprocess.run(["/bin/ps", "-axo", "pid=,args="], capture_output=True, text=True, timeout=10)
        return ex["profile"] in out.stdout

    def recover(self):
        for ex in list(self.executions.values()):
            if ex["phase"] not in ACTIVE:
                continue
            if ex["boot"] != self.boot:
                self.record("stopped", execution=ex["execution"], result="unconfirmed", reason="stale-boot")
                self.record("blocked", reason="stale-boot")
                continue
            if ex["phase"] == "stopping":
                self.begin_stop(ex, ex["reason"], resumed=True)
                continue
            members = self.members(ex)
            if members is None:
                self.log("recovery-scan-failed", execution=ex["execution"])
                continue
            if members:
                self.record("adopted", execution=ex["execution"], sup_gen=self.generation, members=len(members))
                if continuous() >= ex["deadline_continuous"]:
                    self.begin_stop(ex, "deadline")
            elif self.launcher_alive(ex):
                self.log("recovery-launcher-pending", execution=ex["execution"])
            elif ex["phase"] == "prepared":
                self.record("unknown", execution=ex["execution"], result="unknown")
            else:
                self.record("exited", execution=ex["execution"], result="exited")

    def receipt(self, ex):
        return {"execution": ex["execution"], "nonce": ex["nonce"], "phase": ex["phase"],
                "version": ex["version"], "root_pid": ex["root_pid"], "result": ex["result"],
                "reason": ex["reason"], "cursor": ex["cursor"], "directory": ex["directory"]}

    def start(self, msg):
        with self.lock:
            if self.fence or self.blocked:
                return {"error": "fenced", "fence": self.fence, "blocked": self.blocked}
            existing = self.requests.get(msg["request"])
            if existing:
                ex = self.executions[existing]
                if ex["digest"] != msg["digest"]:
                    return {"error": "conflict"}
                return {"receipt": self.receipt(ex), "duplicate": True}
            nonce = secrets.token_hex(12)
            directory = self.home / "domains" / nonce
            directory.mkdir(parents=True)
            prof = self.home / "profiles" / f"{nonce}.sb"
            prof.parent.mkdir(exist_ok=True)
            label, control = f"org.rushdino.validation.label.{nonce}", f"org.rushdino.validation.control.{nonce}"
            prof.write_text(profile(self.actor, directory, label))
            now = continuous()
            fault(self.home, "supervisor-before-prepare")
            try:
                self.record("prepare", execution=f"ex-{nonce[:8]}", request=msg["request"], digest=msg["digest"],
                            nonce=nonce, label=label, control=control, t0=int(time.time()),
                            deadline_continuous=now + msg["deadline_s"], deadline_wall=time.time() + msg["deadline_s"],
                            boot=self.boot, directory=str(directory), mode=msg["mode"], profile=str(prof))
            except JournalError as exc:
                return {"error": "journal_unavailable", "detail": str(exc)}
            ex = self.executions[f"ex-{nonce[:8]}"]
            fault(self.home, "supervisor-after-prepare")
            try:
                flags = os.O_WRONLY | os.O_CREAT | os.O_APPEND
                out = os.open(directory / "stdout", flags, 0o600)
                err = os.open(directory / "stderr", flags, 0o600)
                env = {"PATH": "/usr/bin:/bin", "HOME": str(directory), "TMPDIR": str(directory) + "/"}
                proc = subprocess.Popen(["/usr/bin/sandbox-exec", "-f", str(prof), str(self.actor), msg["mode"],
                                         str(directory)], stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                                        close_fds=True, start_new_session=True, cwd=directory, env=env)
                os.close(out)
                os.close(err)
            except OSError as exc:
                self.record("unknown", execution=ex["execution"], result="launch-failed", detail=str(exc))
                return {"error": "sandbox_unavailable", "detail": str(exc)}
            self.procs[ex["execution"]] = proc
            fault(self.home, "supervisor-after-spawn")
            try:
                self.record("launch", execution=ex["execution"], root_pid=proc.pid)
            except JournalError:
                self.begin_stop(ex, "journal-failure")
                return {"error": "journal_unavailable", "receipt": self.receipt(ex)}
            fault(self.home, "supervisor-after-launch")
            return {"receipt": self.receipt(ex)}

    def begin_stop(self, ex, reason, resumed=False):
        with self.lock:
            if ex["phase"] in TERMINAL or (ex["phase"] == "stopping" and not resumed):
                return False
            requested = time.time()
            try:
                if not resumed:
                    self.record("stopping", execution=ex["execution"], reason=reason)
            except JournalError:
                ex["phase"], ex["reason"] = "stopping", reason
        threading.Thread(target=self.stop_domain, args=(ex, reason, requested), daemon=True).start()
        return True

    def stop_domain(self, ex, reason, requested):
        started = time.monotonic()
        out = subprocess.run([self.scan, ex["label"], ex["control"], "stop", str(ex["t0"])],
                             capture_output=True, text=True, timeout=15)
        summary = next((json.loads(line) for line in reversed(out.stdout.splitlines()) if '"stop"' in line), {})
        result = summary.get("stop", "unconfirmed")
        with self.lock:
            try:
                self.record("stopped", execution=ex["execution"], result=result, reason=reason,
                            requested_wall=requested, elapsed=time.monotonic() - started, scanner=summary)
                if result != "confirmed_stopped":
                    self.record("blocked", reason="unconfirmed-cleanup")
            except JournalError:
                ex["phase"], ex["result"], self.blocked = "stopped", "unconfirmed", True

    def observe(self, ex, limit):
        path = Path(ex["directory"]) / "stdout"
        with path.open("rb") as stream:
            stream.seek(ex["cursor"])
            data = stream.read(min(limit, OUTPUT_CHUNK))
        if data:
            self.record("cursor", execution=ex["execution"], offset=ex["cursor"] + len(data))
        return {"offset": ex["cursor"] - len(data), "data": data.decode("utf-8", "replace"),
                "cursor": ex["cursor"]}

    def monitor(self):
        while True:
            time.sleep(MONITOR_SECONDS)
            with self.lock:
                if (self.last_heartbeat is not None and not self.absent and
                        continuous() - self.last_heartbeat > HEARTBEAT_ABSENT_SECONDS):
                    self.absent = True
                    self.safe_record("server_absent", server_gen=self.server_gen)
                running = [ex for ex in self.executions.values() if ex["phase"] in ("launched", "running")]
                pending = [ex for ex in self.executions.values()
                           if ex["phase"] == "prepared" and ex["execution"] not in self.procs]
            for ex in pending:
                members = self.members(ex)
                with self.lock:
                    if ex["phase"] != "prepared":
                        continue
                    if members:
                        self.safe_record("adopted", execution=ex["execution"], sup_gen=self.generation,
                                         members=len(members))
                    elif members == [] and not self.launcher_alive(ex):
                        self.safe_record("unknown", execution=ex["execution"], result="unknown")
            for ex in running:
                if continuous() >= ex["deadline_continuous"]:
                    self.begin_stop(ex, "deadline")
                    continue
                proc = self.procs.get(ex["execution"])
                if proc is not None and proc.poll() is None:
                    continue
                members = self.members(ex)
                if members == [] and not self.launcher_alive(ex):
                    with self.lock:
                        if ex["phase"] in ("launched", "running"):
                            self.safe_record("exited", execution=ex["execution"], result="exited",
                                             root_exit=proc.returncode if proc else None)

    def safe_record(self, kind, **fields):
        try:
            self.record(kind, **fields)
        except JournalError:
            self.blocked = True

    def handle(self, msg):
        if not verify(self.key, msg):
            return {"error": "unauthenticated"}
        if msg.get("task") != self.task:
            return {"error": "cross-task"}
        kind = msg.get("type")
        with self.lock:
            if kind == "hello":
                if not isinstance(msg.get("server_gen"), int) or msg["server_gen"] <= self.server_gen:
                    return {"error": "stale-generation"}
                self.safe_record("server", server_gen=msg["server_gen"])
                self.last_heartbeat, self.absent = continuous(), False
                return {"sup_gen": self.generation, "boot": self.boot,
                        "executions": [self.receipt(ex) for ex in self.executions.values()]}
            if msg.get("server_gen") != self.server_gen:
                return {"error": "stale-generation"}
            if kind == "heartbeat":
                self.last_heartbeat, self.absent = continuous(), False
                return {"ok": True, "sup_gen": self.generation}
            if kind == "fence":
                if self.fence is None:
                    self.safe_record("fence", reason=msg["reason"])
                targets = [ex for ex in self.executions.values() if ex["phase"] in ("launched", "running")]
        if kind == "fence":
            for ex in targets:
                self.begin_stop(ex, msg["reason"])
            return {"ok": True, "stopping": [ex["execution"] for ex in targets]}
        if kind == "start":
            return self.start(msg)
        if kind == "recovery_query":
            with self.lock:
                eid = self.requests.get(msg["request"])
                if eid is None:
                    return {"state": "not_started"}
                return {"state": self.executions[eid]["phase"], "receipt": self.receipt(self.executions[eid])}
        ex = self.executions.get(msg.get("execution"))
        if ex is None:
            return {"error": "unknown-execution"}
        if kind == "status":
            return {"receipt": self.receipt(ex), "blocked": self.blocked, "absent": self.absent}
        if kind == "observe":
            with self.lock:
                return self.observe(ex, int(msg.get("limit", OUTPUT_CHUNK)))
        if kind == "input":
            if self.fence or ex["phase"] not in ("launched", "running"):
                return {"error": "fenced"}
            with (Path(ex["directory"]) / "input").open("a") as stream:
                stream.write(json.dumps(msg["data"]) + "\n")
            return {"ok": True}
        if kind == "stop":
            if msg.get("expected_version") != ex["version"]:
                return {"error": "stale-version", "version": ex["version"]}
            started = self.begin_stop(ex, msg["reason"])
            return {"ok": True, "started": started, "receipt": self.receipt(ex)}
        return {"error": "unknown-type"}

    def serve_client(self, conn):
        with conn:
            conn.settimeout(2.0)
            try:
                msg = recv(conn)
                reply = self.handle(msg)
            except (FrameError, OSError, ValueError, KeyError, TypeError) as exc:
                self.rejections.append(repr(exc))
                self.log("rejected-frame", error=repr(exc))
                return
            if "error" in reply:
                self.log("rejected", type=msg.get("type"), error=reply["error"])
            try:
                send(conn, seal(self.key, {**reply, "reply_to": msg.get("type"), "sup_gen": self.generation}))
            except (FrameError, OSError):
                pass

    def serve(self):
        path = self.home / "control.sock"
        if path.exists():
            path.unlink()
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        server.bind(str(path))
        os.chmod(path, 0o600)
        server.listen(64)
        self.log("ready", sup_gen=self.generation, pid=os.getpid())
        threading.Thread(target=self.monitor, daemon=True).start()
        while True:
            conn, _ = server.accept()
            threading.Thread(target=self.serve_client, args=(conn,), daemon=True).start()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--home", required=True)
    parser.add_argument("--task", required=True)
    parser.add_argument("--scan", required=True)
    parser.add_argument("--actor", required=True)
    args = parser.parse_args()
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    try:
        supervisor = Supervisor(args.home, args.task, args.scan, args.actor)
    except BlockingIOError:
        print(json.dumps({"event": "already-running"}), file=sys.stderr, flush=True)
        return 3
    supervisor.serve()


if __name__ == "__main__":
    sys.exit(main())
