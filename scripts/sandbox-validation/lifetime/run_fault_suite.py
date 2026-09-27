#!/usr/bin/env python3
"""S03 runner: separate Supervisor launch transaction, owner loss and adoption."""

import argparse
import datetime
import hashlib
import json
import os
import platform
import queue
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "membership"))
sys.path.insert(0, str(HERE))
from support import REPO, Run, compress_logs, digest, effect, write_json  # noqa: E402
import socket  # noqa: E402
import struct  # noqa: E402

from protocol import MAX_FRAME, Journal, canonical, continuous, mac, request, seal  # noqa: E402

PACKAGE = os.environ.get("S03_PACKAGE_MANIFEST")
S02_BASE = "dev 264a12f (PR #185) + b0ac376 ESRCH scanner fix"
STOP_BOUND = 5.0
OBSERVE_SECONDS = 5.0
TASK = "task-a"
CASES = ("idempotency", "crash-controller-before-intent", "crash-supervisor-before-prepare",
         "crash-supervisor-after-prepare", "crash-supervisor-after-spawn", "crash-controller-after-reply",
         "loss-controller", "loss-supervisor", "loss-combined", "deadline-while-down", "cancel-while-down",
         "loss-during-stop", "trigger-cancel", "trigger-deadline", "trigger-revocation", "trigger-parent-abort",
         "trigger-kill-switch", "deadline-polling", "pressure-flood", "channels-probe", "ipc-malformed",
         "ipc-stale", "journal-full-before-launch", "journal-failure-after-launch", "journal-corrupt",
         "journal-torn-tail", "helper-bad-profile", "helper-missing-actor", "helper-scanner-missing",
         "cleanup-unconfirmed", "effects-separate", "stale-boot", "wall-clock-forward", "wall-clock-backward",
         "root-exit-descendants", "root-exit-child-finishes")
OPERATOR_CASES = ("sleep-resume",)


class Controller:
    def __init__(self, env):
        self.env = env
        package = ["--package-manifest", PACKAGE] if PACKAGE else []
        self.proc = subprocess.Popen([sys.executable, str(HERE / "controller.py"), "--home", str(env.home),
                                      "--task", TASK, "--scan", str(env.run.scan), "--actor", str(env.run.actor),
                                      *package],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, cwd=HERE,
                                     start_new_session=True)
        env.pids.append(self.proc.pid)
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()
        self.ready = self.next(20)
        env.log("controller-start", pid=self.proc.pid, ready=self.ready)

    def read(self):
        for line in self.proc.stdout:
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def next(self, timeout):
        try:
            value = self.lines.get(timeout=timeout)
        except queue.Empty:
            return {"error": "controller-timeout"}
        return value if value is not None else {"error": "controller-exited"}

    def cmd(self, op, timeout=30, **fields):
        try:
            self.proc.stdin.write(json.dumps({"op": op, **fields}) + "\n")
            self.proc.stdin.flush()
        except (BrokenPipeError, OSError):
            return {"error": "controller-exited"}
        reply = self.next(timeout)
        self.env.log("controller-cmd", op=op, fields=fields, reply=reply)
        return reply

    def kill(self):
        os.kill(self.proc.pid, signal.SIGKILL)
        self.proc.wait()
        self.env.log("controller-killed", pid=self.proc.pid)


class Env:
    def __init__(self, out, work):
        self.out, self.work = out, work
        self.run = Run(out, work)
        self.home = work / "home"
        (self.home / "faults").mkdir(parents=True)
        key = self.home / "supervisor.key"
        key.write_bytes(secrets.token_bytes(32))
        key.chmod(0o600)
        self.pids, self.timeline = [], out / "timeline.jsonl"

    def log(self, event, **fields):
        self.run.record(self.timeline, {"event": event, **fields})

    def fault(self, point):
        (self.home / "faults" / point).touch()
        self.log("fault-armed", point=point)

    def journal(self):
        path = self.home / "journal.jsonl"
        return [json.loads(line)["r"] for line in path.read_text().splitlines() if line] if path.exists() else []

    def records(self, kind, request_id=None):
        rows = [r for r in self.journal() if r["kind"] == kind]
        return [r for r in rows if r.get("request") == request_id] if request_id else rows

    def domains(self):
        found = {}
        paths = [*sorted(self.home.glob("journal.jsonl.corrupt-*")), self.home / "journal.before-boot-rewrite",
                 self.home / "journal.jsonl"]
        for path in paths:
            if not path.exists():
                continue
            for line in path.read_bytes().splitlines():
                try:
                    r = json.loads(line)["r"]
                    if r["kind"] == "prepare":
                        found[r["nonce"]] = {"name": r["nonce"], "directory": r["directory"], "label": r["label"],
                                             "control": r["control"]}
                except (ValueError, KeyError, TypeError):
                    continue
        return list(found.values())

    def supervisor_pids(self):
        out = subprocess.run(["/usr/bin/pgrep", "-f", f"(supervisor.py|rushdino-supervisor-probe) --home {self.home} "],
                             capture_output=True, text=True)
        return [int(p) for p in out.stdout.split()]

    def kill_supervisor(self):
        pids = self.supervisor_pids()
        for pid in pids:
            os.kill(pid, signal.SIGKILL)
        deadline = time.monotonic() + 5
        while self.supervisor_pids() and time.monotonic() < deadline:
            time.sleep(0.05)
        self.log("supervisor-killed", pids=pids)
        return pids

    def members(self, domain):
        return [r for r in self.run.rows({"name": domain["name"], **domain}) if r["class"] == "member"]

    def stale(self, gen, execution):
        try:
            return request(self.home / "control.sock", (self.home / "supervisor.key").read_bytes(),
                           {"type": "status", "task": TASK, "server_gen": gen, "execution": execution})
        except Exception as exc:
            return {"error": repr(exc)}

    def wait_phase(self, ctl, req, phases, timeout):
        started = time.monotonic()
        while time.monotonic() - started < timeout:
            status = ctl.cmd("status", request=req, timeout=5)
            if status.get("receipt", {}).get("phase") in phases:
                return status, time.monotonic() - started
            time.sleep(0.05)
        return status, None

    def observe_after(self, domain, others):
        base = effect(domain["directory"])
        initial = [effect(d["directory"]) for d in others]
        samples, started = [], time.monotonic()
        while time.monotonic() - started < OBSERVE_SECONDS:
            samples.append({"t": time.monotonic() - started, "effect": effect(domain["directory"])})
            time.sleep(0.1)
        final = [effect(d["directory"]) for d in others]
        return {"stable": all(s["effect"] == base for s in samples), "members_left": len(self.members(domain)),
                "others_continue": all(b["bytes"] > a["bytes"] for a, b in zip(initial, final)),
                "samples": len(samples)}


def payload(n=1):
    return {"argv": ["label_workload", "chatty"], "n": n}


def stop_and_check(env, ctl, req, others, result, expected_reason=None):
    requested = time.monotonic()
    reply = ctl.cmd("stop", request=req, reason="cancel")
    status, waited = env.wait_phase(ctl, req, ("stopped",), 10)
    receipt = status.get("receipt", {})
    stopped = [r for r in env.journal() if r["kind"] == "stopped" and r["execution"] == receipt.get("execution")]
    domain = next(d for d in env.domains() if d["name"] == receipt.get("nonce"))
    observed = env.observe_after(domain, others)
    ok = (receipt.get("result") == "confirmed_stopped" and waited is not None and
          time.monotonic() - requested - OBSERVE_SECONDS <= STOP_BOUND + 1 and
          observed["stable"] and observed["members_left"] == 0 and observed["others_continue"] and
          (expected_reason is None or receipt.get("reason") == expected_reason))
    result.setdefault("checks", {})["stop"] = {"reply": reply, "receipt": receipt, "stop_seconds": waited,
                                               "journal": stopped, "observation": observed, "ok": ok}
    return ok


def distinct_roots(env, request_id):
    roots = set()
    for prep in env.records("prepare", request_id):
        ids = Path(prep["directory"]) / "identities.jsonl"
        if ids.exists():
            roots.update(json.loads(l)["pid"] for l in ids.read_text().splitlines()
                         if l and json.loads(l).get("role") == "chatty")
    return roots


def case_idempotency(env, others, result):
    ctl = Controller(env)
    concurrent = ctl.cmd("launch_concurrent", request="r1", payload=payload(), n=8, deadline_s=25)
    digest_value = hashlib.sha256(canonical(payload())).hexdigest()
    retries = ctl.cmd("raw_concurrent", type="start", n=8,
                      fields={"request": "r1", "digest": digest_value, "mode": "chatty", "deadline_s": 25})
    conflict = ctl.cmd("launch", request="r1", payload=payload(2))
    raw_conflict = ctl.cmd("raw", type="start", fields={"request": "r1", "digest": "0" * 64, "mode": "chatty",
                                                         "deadline_s": 25})
    time.sleep(0.5)
    prepares = env.records("prepare", "r1")
    receipts = {r["receipt"]["execution"] for r in concurrent["results"] + retries["results"] if r.get("receipt")}
    result["checks"] = {"prepares": len(prepares), "distinct_receipts": sorted(receipts),
                        "roots": sorted(distinct_roots(env, "r1")), "conflict": conflict,
                        "raw_conflict": raw_conflict.get("error")}
    ok = (len(prepares) == 1 and len(receipts) == 1 and len(distinct_roots(env, "r1")) == 1 and
          conflict.get("error") == "conflict" and raw_conflict.get("error") == "conflict")
    return stop_and_check(env, ctl, "r1", others, result) and ok


def crash_case(env, others, result, point, expect):
    ctl = Controller(env)
    env.fault(point)
    first = ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25, timeout=15)
    if point.startswith("controller"):
        ctl.proc.wait(timeout=5)
    else:
        ctl.kill()
    time.sleep(0.5)
    before_restart = {"supervisors": env.supervisor_pids(), "prepares": len(env.records("prepare", "r1")),
                      "launches": len(env.records("launch"))}
    ctl2 = Controller(env)
    info = ctl2.cmd("info")
    time.sleep(1.5)
    state = info.get("ledger", {}).get("requests", {}).get("r1", {}).get("state")
    retry = ctl2.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    roots = distinct_roots(env, "r1")
    result["checks"] = {"first": first, "before_restart": before_restart, "reconciled": info.get("reconciled"),
                        "ledger_state": state, "retry": retry, "prepares": len(env.records("prepare", "r1")),
                        "roots": sorted(roots), "journal_kinds": [r["kind"] for r in env.journal()]}
    ok = expect(env, state, retry, roots)
    if env.records("prepare", "r1") and retry.get("receipt", {}).get("phase") in ("launched", "running"):
        return stop_and_check(env, ctl2, "r1", others, result) and ok
    return ok


def expect_not_started(env, state, retry, roots):
    return (state in (None, "not_started") and len(env.records("prepare", "r1")) == 1 and
            retry.get("receipt") is not None and len(roots) == 1)


def expect_unknown(env, state, retry, roots):
    return (state == "unknown" and len(env.records("prepare", "r1")) == 1 and not roots and
            retry.get("state") == "unknown" and retry.get("error") == "uncertain")


def expect_adopted(env, state, retry, roots):
    return (state == "launched" and len(env.records("prepare", "r1")) == 1 and len(env.records("adopted")) == 1 and
            retry.get("duplicate") and len(roots) == 1)


def expect_receipt(env, state, retry, roots):
    return (state == "launched" and len(env.records("prepare", "r1")) == 1 and retry.get("duplicate") and
            len(roots) == 1)


def loss_case(env, others, result, which):
    ctl = Controller(env)
    launch = ctl.cmd("launch", request="r1", payload=payload(), deadline_s=28)
    execution = launch["receipt"]["execution"]
    domain = env.domains()[0]
    time.sleep(1.0)
    first = ctl.cmd("observe", request="r1", limit=400)
    old_gen = ctl.ready["gen"]
    if which in ("controller", "combined"):
        ctl.kill()
    if which in ("supervisor", "combined"):
        env.kill_supervisor()
    effect_before = effect(domain["directory"])
    time.sleep(7.0)
    effect_after = effect(domain["directory"])
    root = next(r for r in env.members(domain) if r["pid"] == launch["receipt"]["root_pid"])
    absent = env.records("server_absent")
    ctl2 = Controller(env)
    info = ctl2.cmd("info")
    stale = env.stale(old_gen, execution)
    resumed = ctl2.cmd("observe", request="r1", limit=400)
    lines = [json.loads(l)["seq"] for l in (first["data"] + resumed["data"]).splitlines()
             if l.startswith('{"event":"line"') and l.endswith("}")]
    result["checks"] = {"continued": effect_after["bytes"] > effect_before["bytes"], "root_ppid": root["ppid"],
                        "server_absent": absent, "info_spawned": info.get("supervisor_spawned"),
                        "adopted": env.records("adopted"), "stale_generation": stale.get("error"),
                        "cursor_first": first["cursor"], "resume_offset": resumed.get("offset"),
                        "sequence_contiguous": lines == list(range(lines[0], lines[0] + len(lines))) if lines else False}
    c = result["checks"]
    ok = (c["continued"] and c["stale_generation"] == "stale-generation" and
          c["resume_offset"] == c["cursor_first"] and c["sequence_contiguous"])
    c["root_name"] = root["name"]
    ok = ok and root["name"] == "label_workload"
    if which == "controller":
        since = absent[0].get("since_last_heartbeat") if absent else None
        c["absent_after_seconds"] = since
        ok = (ok and since is not None and 6.0 <= since <= 6.3 and info.get("supervisor_spawned") is None and
              not c["adopted"])
    else:
        ok = ok and root["ppid"] == 1 and info.get("supervisor_spawned") and len(c["adopted"]) == 1
    return stop_and_check(env, ctl2, "r1", others, result) and ok


def case_deadline_while_down(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=4)
    time.sleep(1.0)
    ctl.kill()
    env.kill_supervisor()
    time.sleep(5.0)
    domain = env.domains()[0]
    still = len(env.members(domain))
    restarted = time.monotonic()
    ctl2 = Controller(env)
    status, waited = env.wait_phase(ctl2, "r1", ("stopped",), 10)
    elapsed = time.monotonic() - restarted
    observed = env.observe_after(domain, others)
    receipt = status.get("receipt", {})
    result["checks"] = {"members_while_down": still, "restart_to_stopped": elapsed, "receipt": receipt,
                        "observation": observed}
    return (still > 0 and receipt.get("reason") == "deadline" and receipt.get("result") == "confirmed_stopped" and
            elapsed <= STOP_BOUND + 3 and observed["stable"] and observed["others_continue"])


def case_cancel_while_down(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=28)
    time.sleep(1.0)
    env.kill_supervisor()
    failed = ctl.cmd("stop", request="r1", reason="cancel", timeout=15)
    ctl.kill()
    domain = env.domains()[0]
    still = len(env.members(domain))
    restarted = time.monotonic()
    ctl2 = Controller(env)
    status, waited = env.wait_phase(ctl2, "r1", ("stopped",), 10)
    elapsed = time.monotonic() - restarted
    observed = env.observe_after(domain, others)
    receipt = status.get("receipt", {})
    result["checks"] = {"stop_while_down": failed, "members_while_down": still, "reconciled": ctl2.ready,
                        "restart_to_stopped": elapsed, "receipt": receipt, "observation": observed}
    return (still > 0 and "error" in failed and receipt.get("reason") == "cancel" and
            receipt.get("result") == "confirmed_stopped" and elapsed <= STOP_BOUND + 3 and observed["stable"] and
            observed["others_continue"])


def case_loss_during_stop(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=28)
    time.sleep(1.0)
    ctl.cmd("stop", request="r1", reason="cancel")
    ctl.kill()
    env.kill_supervisor()
    ctl2 = Controller(env)
    status, waited = env.wait_phase(ctl2, "r1", ("stopped",), 10)
    domain = env.domains()[0]
    observed = env.observe_after(domain, others)
    kinds = [r["kind"] for r in env.journal() if r.get("execution") == status.get("receipt", {}).get("execution")]
    result["checks"] = {"receipt": status.get("receipt"), "kinds": kinds, "observation": observed}
    return (status.get("receipt", {}).get("result") == "confirmed_stopped" and "adopted" not in kinds and
            kinds.count("stopping") == 1 and observed["stable"] and observed["others_continue"])


def stop_records(env, execution):
    rows = [r for r in env.journal() if r.get("execution") == execution and r["kind"] in ("stopping", "stopped")]
    stopping = next((r for r in rows if r["kind"] == "stopping"), None)
    stopped = next((r for r in rows if r["kind"] == "stopped"), None)
    return {"stopping": stopping, "stopped": stopped,
            "stop_seconds": stopped["wall"] - stopping["wall"] if stopping and stopped else None}


def wait_stopped(env, execution, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        records = stop_records(env, execution)
        if records["stopped"]:
            return records
        time.sleep(0.05)
    return stop_records(env, execution)


def case_trigger(env, others, result, trigger):
    ctl = Controller(env)
    deadline_a = 3 if trigger == "deadline" else 25
    a = ctl.cmd("launch", request="r1", payload=payload(1), deadline_s=deadline_a)["receipt"]
    b = ctl.cmd("launch", request="r2", payload=payload(2), deadline_s=25)["receipt"]
    time.sleep(0.5)
    task_level = trigger in ("revocation", "parent_abort", "kill_switch")
    fired = time.time()
    if trigger == "cancel":
        reply = ctl.cmd("stop", request="r1", reason="cancel")
    elif trigger == "deadline":
        reply = {"deadline_wall": env.records("prepare", "r1")[0]["deadline_wall"]}
        fired = reply["deadline_wall"]
    else:
        reply = ctl.cmd("fence", reason=trigger)
    targets = [a, b] if task_level else [a]
    records = {t["execution"]: wait_stopped(env, t["execution"], 10 + deadline_a) for t in targets}
    input_stopped = ctl.cmd("input", request="r1", data="after-trigger")
    input_other = ctl.cmd("input", request="r2", data="after-trigger")
    admission = ctl.cmd("launch", request="r3", payload=payload(3), deadline_s=25)
    domains = {d["name"]: d for d in env.domains()}
    observed = env.observe_after(domains[a["nonce"]], others + ([] if task_level else [domains[b["nonce"]]]))
    result["checks"] = {"reply": reply, "records": records, "input_stopped": input_stopped,
                        "input_other": input_other, "admission": admission, "observation": observed,
                        "trigger_to_stopping": {e: r["stopping"]["wall"] - fired for e, r in records.items()
                                                if r["stopping"]}}
    reason = trigger
    ok = all(r["stopping"] and r["stopping"]["reason"] == reason and r["stopped"] and
             r["stopped"]["result"] == "confirmed_stopped" and r["stop_seconds"] <= STOP_BOUND and
             r["stopping"]["wall"] - fired <= 1.0 for r in records.values())
    ok = ok and input_stopped.get("error") == "fenced" and observed["stable"] and observed["others_continue"]
    if task_level:
        ok = ok and admission.get("error") == "fenced" and input_other.get("error") == "fenced"
    else:
        ok = ok and "receipt" in admission and input_other.get("ok") is True
        for req in ("r2", "r3"):
            stop_and_check(env, ctl, req, others, result.setdefault("cleanup_stops", {}))
    return ok


def case_deadline_polling(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=3)
    execution = env.records("prepare", "r1")[0]["execution"]
    polls, started = 0, time.monotonic()
    while time.monotonic() - started < 6:
        ctl.cmd("status", request="r1", timeout=5)
        ctl.cmd("observe", request="r1", limit=64, timeout=5)
        ctl.cmd("raw", type="heartbeat", timeout=5)
        polls += 3
        time.sleep(0.05)
    records = wait_stopped(env, execution)
    prep = env.records("prepare", "r1")[0]
    late = records["stopping"]["continuous"] - prep["deadline_continuous"] if records["stopping"] else None
    result["checks"] = {"polls": polls, "records": records, "stopping_after_deadline": late}
    return (records["stopping"] and records["stopping"]["reason"] == "deadline" and late is not None and
            0 <= late <= 0.5 and records["stopped"]["result"] == "confirmed_stopped")


def stalled_clients(env, count):
    held = []
    for index in range(count):
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.connect(str(env.home / "control.sock"))
        if index % 2:
            sock.sendall(struct.pack(">I", 1000))
        held.append(sock)
    return held


def case_pressure_flood(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload={"mode": "flood"}, mode="flood", deadline_s=25)
    time.sleep(1.0)
    held = stalled_clients(env, 32)
    reads = [ctl.cmd("observe", request="r1", limit=65536) for _ in range(3)]
    ok = stop_and_check(env, ctl, "r1", others, result)
    for sock in held:
        sock.close()
    domain = env.domains()[0]
    size = (Path(domain["directory"]) / "stdout").stat().st_size
    result["checks"].update({"stdout_bytes": size, "stalled_clients": len(held),
                             "observe_sizes": [len(r.get("data", "")) for r in reads]})
    return ok and size > 1024 * 1024 and all(0 < len(r.get("data", "")) <= 16384 for r in reads)


def case_channels_probe(env, others, result):
    ctl = Controller(env)
    home = env.home
    args = [str(home / "control.sock"), str(home / "supervisor.key"), str(home / "journal.jsonl")]
    ctl.cmd("launch", request="r1", payload={"mode": "probe", "args": args}, mode="probe", deadline_s=25)
    domain = env.domains()[0]
    probe_path = Path(domain["directory"]) / "probe"
    deadline = time.monotonic() + 5
    while not probe_path.exists() and time.monotonic() < deadline:
        time.sleep(0.05)
    probe = json.loads(probe_path.read_text().splitlines()[0]) if probe_path.exists() else {}
    time.sleep(0.5)
    ok = stop_and_check(env, ctl, "r1", others, result)
    result["checks"]["probe"] = probe
    return (ok and probe.get("open_fds") == [0, 1, 2] and probe.get("connect_errno", 0) != 0 and
            probe.get("key_read_errno", 0) != 0 and probe.get("journal_read_errno", 0) != 0 and
            probe.get("journal_write_errno", 0) != 0)


def raw_exchange(env, data, close_write=False):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(4)
        sock.connect(str(env.home / "control.sock"))
        sock.sendall(data)
        if close_write:
            sock.shutdown(socket.SHUT_WR)
        try:
            return sock.recv(65536)
        except OSError as exc:
            return repr(exc).encode()


def frame(value):
    data = value if isinstance(value, bytes) else json.dumps(value).encode()
    return struct.pack(">I", len(data)) + data


def case_ipc_malformed(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    key = (env.home / "supervisor.key").read_bytes()
    pid_before = env.supervisor_pids()
    held = stalled_clients(env, 16)
    status = ctl.cmd("status", request="r1")["receipt"]
    wrong_version = {"type": "status", "task": TASK, "server_gen": ctl.ready["gen"], "execution": status["execution"],
                     "v": 99}
    wrong_version["mac"] = mac(key, wrong_version)
    attacks = {"garbage": b"garbage bytes without a frame", "oversized_header": struct.pack(">I", MAX_FRAME + 1),
               "huge_header": struct.pack(">I", 2**31), "truncated": struct.pack(">I", 100) + b"{\"type\"",
               "not_json": frame(b"\xff\xfe not json"), "json_list": frame([1, 2, 3]),
               "unsigned": frame({"type": "fence", "task": TASK, "server_gen": ctl.ready["gen"], "reason": "x"}),
               "wrong_version": frame(wrong_version), "empty_frame": struct.pack(">I", 0)}
    replies = {}
    for name, data in attacks.items():
        reply = raw_exchange(env, data, close_write=True)
        replies[name] = reply[:200].decode("utf-8", "replace")
    ok = stop_and_check(env, ctl, "r1", others, result)
    for sock in held:
        sock.close()
    alive = env.supervisor_pids() == pid_before
    fenced = env.records("fence")
    result["checks"].update({"replies": replies, "supervisor_same_pid": alive, "fence_records": fenced})
    return ok and alive and not fenced and all(
        "unauthenticated" in r or r == "" for n, r in replies.items() if n in ("unsigned", "wrong_version")) and all(
        '"mac"' not in r or "error" in r for r in replies.values())


def case_ipc_stale(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    key = (env.home / "supervisor.key").read_bytes()
    status = ctl.cmd("status", request="r1")["receipt"]
    gen, execution, version = ctl.ready["gen"], status["execution"], status["version"]
    sock = env.home / "control.sock"
    base = {"task": TASK, "server_gen": gen}

    def attempt(message, use_key=key):
        try:
            return request(sock, use_key, message)
        except Exception as exc:
            return {"error": repr(exc)}

    attempts = {
        "cross_task_stop": attempt({**base, "task": "task-b", "type": "stop", "execution": execution,
                                    "reason": "x", "expected_version": version}),
        "cross_task_fence": attempt({**base, "task": "task-b", "type": "fence", "reason": "x"}),
        "wrong_key": attempt({**base, "type": "stop", "execution": execution, "reason": "x",
                              "expected_version": version}, b"k" * 32),
        "stale_generation": attempt({**base, "server_gen": gen - 1, "type": "stop", "execution": execution,
                                     "reason": "x", "expected_version": version}),
        "stale_hello": attempt({**base, "server_gen": gen, "type": "hello"}),
        "stale_version": attempt({**base, "type": "stop", "execution": execution, "reason": "x",
                                  "expected_version": version - 1}),
        "unknown_execution": attempt({**base, "type": "stop", "execution": "ex-00000000", "reason": "x",
                                      "expected_version": 1}),
    }
    domain = env.domains()[0]
    before = effect(domain["directory"])
    time.sleep(1.0)
    running = len(env.members(domain)) > 0 and effect(domain["directory"])["bytes"] > before["bytes"]
    changed = env.records("stopping") + env.records("fence")
    ok = stop_and_check(env, ctl, "r1", others, result)
    result["checks"].update({"attempts": attempts, "still_running": running, "state_changes": changed})
    expected = {"cross_task_stop": "cross-task", "cross_task_fence": "cross-task", "stale_generation":
                "stale-generation", "stale_hello": "stale-generation", "stale_version": "stale-version",
                "unknown_execution": "unknown-execution"}
    return (ok and running and not changed and all(attempts[k].get("error") == v for k, v in expected.items()) and
            "unauthenticated" in attempts["wrong_key"].get("error", "") + json.dumps(attempts["wrong_key"]))


def labelled_members(env):
    return {d["name"]: len(env.members(d)) for d in env.domains()}


def case_journal_full_before_launch(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r0", payload=payload(0), deadline_s=25)
    stop_and_check(env, ctl, "r0", others, result.setdefault("warmup", {}))
    env.fault("supervisor-fsize")
    time.sleep(0.5)
    before = len(env.journal())
    reply = ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    retry = ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    result["checks"] = {"reply": reply, "retry": retry, "journal_records_before": before,
                        "journal_records_after": len(env.journal()), "prepares": len(env.records("prepare")),
                        "members": labelled_members(env)}
    return (reply.get("error") == "journal_unavailable" and not env.records("prepare", "r1") and
            not any(labelled_members(env).values()) and retry.get("error") in ("journal_unavailable", "fenced"))


def case_journal_failure_after_launch(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    env.fault("supervisor-fsize")
    time.sleep(0.5)
    failed = ctl.cmd("observe", request="r1", limit=128)
    deadline = time.monotonic() + 8
    status = {}
    while time.monotonic() < deadline:
        status = ctl.cmd("status", request="r1")
        if status.get("receipt", {}).get("phase") == "stopped":
            break
        time.sleep(0.05)
    domain = env.domains()[0]
    observed = env.observe_after(domain, others)
    admission = ctl.cmd("launch", request="r2", payload=payload(2), deadline_s=25)
    receipt = status.get("receipt", {})
    result["checks"] = {"observe": failed, "status": status, "observation": observed, "admission": admission}
    return (failed.get("error") == "journal_unavailable" and receipt.get("phase") == "stopped" and
            receipt.get("result") == "unconfirmed" and receipt.get("durable") is False and status.get("blocked") and
            observed["members_left"] == 0 and observed["stable"] and observed["others_continue"] and
            "receipt" not in admission)


def tamper(env, mode, execution=None):
    path = env.home / "journal.jsonl"
    lines = path.read_bytes().split(b"\n")
    if mode == "flip":
        index = next(i for i, l in enumerate(lines) if l and json.loads(l)["r"].get("execution") == execution and
                     json.loads(l)["r"]["kind"] == "prepare")
        line = bytearray(lines[index])
        at = line.index(b'"mode":"') + 8
        line[at] = ord("X")
        lines[index] = bytes(line)
        path.write_bytes(b"\n".join(lines))
        return index + 1
    if mode == "forge":
        forged = {"r": {"kind": "stopped", "execution": execution, "result": "confirmed_stopped", "seq": 10**6,
                        "prev": "", "wall": time.time(), "continuous": 0}, "mac": "0" * 64}
        with path.open("ab") as stream:
            stream.write(canonical(forged) + b"\n")
        return len(lines)
    with path.open("ab") as stream:
        stream.write(b'{"r":{"kind":"cursor","exec')
    return len(lines)


def case_journal_corrupt(env, others, result):
    ctl = Controller(env)
    a = ctl.cmd("launch", request="r1", payload=payload(1), deadline_s=25)["receipt"]
    b = ctl.cmd("launch", request="r2", payload=payload(2), deadline_s=25)["receipt"]
    time.sleep(0.5)
    ctl.kill()
    env.kill_supervisor()
    flipped = tamper(env, "flip", b["execution"])
    tamper(env, "forge", a["execution"])
    ctl2 = Controller(env)
    status_a = ctl2.cmd("status", request="r1")
    status_b = ctl2.cmd("status", request="r2")
    admission = ctl2.cmd("launch", request="r3", payload=payload(3), deadline_s=25)
    domains = {r["nonce"]: r for r in env.records("prepare")}
    b_members = len(env.members({"name": b["nonce"], "directory": b["directory"],
                                 "label": f"org.rushdino.validation.label.{b['nonce']}",
                                 "control": f"org.rushdino.validation.control.{b['nonce']}"}))
    ok = stop_and_check(env, ctl2, "r1", others, result)
    quarantined = sorted(p.name for p in env.home.glob("journal.jsonl.corrupt-*"))
    result["checks"].update({"flipped_line": flipped, "status_a": status_a, "status_b": status_b,
                             "admission": admission, "b_members_unmanaged": b_members, "quarantined": quarantined,
                             "blocked": env.records("blocked"), "adopted": env.records("adopted")})
    return (ok and status_a.get("receipt", {}).get("phase") == "running" and
            status_b.get("error") == "unknown-execution" and admission.get("error") == "fenced" and
            len(quarantined) == 1 and any(r["reason"] == "journal-corrupt" for r in env.records("blocked")) and
            b["nonce"] not in domains)


def case_journal_torn_tail(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    ctl.kill()
    env.kill_supervisor()
    tamper(env, "torn")
    ctl2 = Controller(env)
    status = ctl2.cmd("status", request="r1")
    ok = stop_and_check(env, ctl2, "r1", others, result)
    admission = ctl2.cmd("launch", request="r2", payload=payload(2), deadline_s=25)
    result["checks"].update({"status": status, "admission": admission, "blocked": env.records("blocked"),
                             "generation": env.records("generation")[-1]})
    ok = ok and status.get("receipt", {}).get("phase") == "running" and not env.records("blocked")
    ok = ok and "receipt" in admission
    if "receipt" in admission:
        stop_and_check(env, ctl2, "r2", others, result.setdefault("cleanup_stops", {}))
    return ok


def case_helper(env, others, result, point):
    ctl = Controller(env)
    env.fault(point)
    reply = ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    result["checks"] = {"reply": reply, "prepares": len(env.records("prepare")), "members": labelled_members(env),
                        "domain_dirs": sorted(p.name for p in (env.home / "domains").glob("*"))}
    identities = [p for p in (env.home / "domains").glob("*/identities.jsonl")]
    return (reply.get("error") == "sandbox_unavailable" and not env.records("prepare") and not identities and
            not any(labelled_members(env).values()))


def case_stop_failure(env, others, result, point):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    env.fault(point)
    stop = ctl.cmd("stop", request="r1", reason="cancel")
    deadline = time.monotonic() + 8
    status = {}
    while time.monotonic() < deadline:
        status = ctl.cmd("status", request="r1")
        if status.get("receipt", {}).get("phase") == "stopped":
            break
        time.sleep(0.05)
    domain = env.domains()[0]
    members = len(env.members(domain))
    admission = ctl.cmd("launch", request="r2", payload=payload(2), deadline_s=25)
    receipt = status.get("receipt", {})
    result["checks"] = {"stop": stop, "status": status, "members_after": members, "admission": admission,
                        "blocked": env.records("blocked"), "injected": point}
    return (receipt.get("result") == "unconfirmed" and receipt.get("effects") == "unknown" and
            status.get("blocked") and admission.get("error") == "fenced" and
            any(r["reason"] == "unconfirmed-cleanup" for r in env.records("blocked")))


def case_effects_separate(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    ok = stop_and_check(env, ctl, "r1", others, result)
    receipt = result["checks"]["stop"]["receipt"]
    return ok and receipt.get("result") == "confirmed_stopped" and receipt.get("effects") == "unknown"


def rewrite_boot(env, boot):
    key = (env.home / "supervisor.key").read_bytes()
    path = env.home / "journal.jsonl"
    bodies = [json.loads(line)["r"] for line in path.read_text().splitlines() if line]
    path.rename(env.home / "journal.before-boot-rewrite")
    journal = Journal(path, key)
    for body in bodies:
        fields = {k: v for k, v in body.items() if k not in ("kind", "seq", "prev", "wall", "continuous")}
        if body["kind"] == "prepare":
            fields["boot"] = boot
        journal.append(body["kind"], **fields)


def case_stale_boot(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=25)
    time.sleep(0.5)
    ctl.kill()
    env.kill_supervisor()
    rewrite_boot(env, "00000000-0000-0000-0000-000000000000")
    ctl2 = Controller(env)
    status = ctl2.cmd("status", request="r1")
    domain = env.domains()[0]
    before = effect(domain["directory"])
    time.sleep(1.0)
    alive = len(env.members(domain)) > 0 and effect(domain["directory"])["bytes"] > before["bytes"]
    admission = ctl2.cmd("launch", request="r2", payload=payload(2), deadline_s=25)
    receipt = status.get("receipt", {})
    result["checks"] = {"status": status, "old_identity_not_signalled": alive, "admission": admission,
                        "blocked": env.records("blocked")}
    return (receipt.get("phase") == "stopped" and receipt.get("result") == "unconfirmed" and
            receipt.get("reason") is None and alive and admission.get("error") == "fenced" and
            any(r["reason"] == "stale-boot" for r in env.records("blocked")))


def case_wall_clock(env, others, result, offset):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=3)
    (env.home / "faults" / "supervisor-wall-offset").write_text(str(offset))
    env.log("wall-offset", seconds=offset)
    execution = env.records("prepare", "r1")[0]["execution"]
    records = wait_stopped(env, execution, 10)
    prep = env.records("prepare", "r1")[0]
    late = records["stopping"]["continuous"] - prep["deadline_continuous"] if records["stopping"] else None
    wall_shift = records["stopping"]["wall"] - prep["deadline_wall"] if records["stopping"] else None
    domain = env.domains()[0]
    observed = env.observe_after(domain, others)
    result["checks"] = {"offset": offset, "records": records, "stopping_after_deadline": late,
                        "recorded_wall_minus_deadline_wall": wall_shift, "observation": observed}
    return (late is not None and 0 <= late <= 0.5 and records["stopping"]["reason"] == "deadline" and
            abs(wall_shift - offset) < 5 and records["stopped"]["result"] == "confirmed_stopped" and
            observed["stable"] and observed["others_continue"])


def case_sleep_resume(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload=payload(), deadline_s=20)
    execution = env.records("prepare", "r1")[0]["execution"]
    print(json.dumps({"operator": "Put the Mac to sleep now for at least 30 seconds, then wake it "
                      "(Apple menu > Sleep, or `pmset sleepnow`). Waiting up to 10 minutes."}), flush=True)
    start_cont, start_raw = continuous(), time.clock_gettime(time.CLOCK_UPTIME_RAW)
    slept = 0.0
    deadline = time.monotonic() + 600
    while time.monotonic() < deadline and slept < 25:
        time.sleep(1)
        slept = (continuous() - start_cont) - (time.clock_gettime(time.CLOCK_UPTIME_RAW) - start_raw)
    woke = continuous()
    records = wait_stopped(env, execution, 15)
    prep = env.records("prepare", "r1")[0]
    stopping = records["stopping"]
    result["checks"] = {"slept_seconds": slept, "records": records,
                        "deadline_passed_during_sleep": prep["deadline_continuous"] < woke,
                        "stopping_after_wake": stopping["continuous"] - woke if stopping else None}
    if slept < 25:
        result["reason"] = "no host sleep observed"
        return False
    return (stopping and stopping["reason"] == "deadline" and records["stopped"]["result"] == "confirmed_stopped" and
            stopping["continuous"] >= prep["deadline_continuous"])


def wait_root_exit(ctl, req, timeout=6):
    deadline = time.monotonic() + timeout
    status = {}
    while time.monotonic() < deadline:
        status = ctl.cmd("status", request=req, timeout=5)
        if status.get("receipt", {}).get("root_exit") is not None:
            break
        time.sleep(0.05)
    return status


def case_root_exit_descendants(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload={"mode": "orphan", "args": ["25"]}, mode="orphan", deadline_s=28)
    status = wait_root_exit(ctl, "r1")
    domain = env.domains()[0]
    before = effect(domain["directory"])
    time.sleep(1.5)
    after = effect(domain["directory"])
    members = env.members(domain)
    again = ctl.cmd("status", request="r1")
    receipt = again.get("receipt", {})
    ok = stop_and_check(env, ctl, "r1", others, result)
    result["checks"].update({"after_root_exit": status.get("receipt"), "members_after_root_exit": len(members),
                             "member_names": sorted({m["name"] for m in members}),
                             "effects_continue": after["bytes"] > before["bytes"], "status_later": receipt,
                             "root_exit_records": env.records("root_exit")})
    return (ok and status.get("receipt", {}).get("root_exit") == 0 and receipt.get("phase") in ("launched", "running")
            and receipt.get("result") is None and len(members) >= 1 and after["bytes"] > before["bytes"]
            and len(env.records("root_exit")) == 1)


def case_root_exit_child_finishes(env, others, result):
    ctl = Controller(env)
    ctl.cmd("launch", request="r1", payload={"mode": "orphan", "args": ["3"]}, mode="orphan", deadline_s=28)
    first = wait_root_exit(ctl, "r1").get("receipt", {})
    status, waited = env.wait_phase(ctl, "r1", ("exited",), 10)
    receipt = status.get("receipt", {})
    domain = env.domains()[0]
    result["checks"] = {"after_root_exit": first, "final": receipt, "seconds_to_exited": waited,
                        "members_left": len(env.members(domain))}
    return (first.get("phase") in ("launched", "running") and receipt.get("phase") == "exited" and
            receipt.get("root_exit") == 0 and waited is not None and result["checks"]["members_left"] == 0)


def execute(case, out, work):
    out.mkdir()
    work.mkdir()
    env = Env(out, work)
    result = {"case": case, "verdict": "HARNESS_LIMITED"}
    try:
        result["binaries"] = env.run.build()
        other = env.run.start("controls-other")
        sentinel = env.run.start("controls-sentinel", confined=False)
        others = [other, sentinel]
        crash = {"crash-controller-before-intent": expect_not_started,
                 "crash-supervisor-before-prepare": expect_not_started,
                 "crash-supervisor-after-prepare": expect_unknown,
                 "crash-supervisor-after-spawn": expect_adopted,
                 "crash-controller-after-reply": expect_receipt}
        if case == "idempotency":
            ok = case_idempotency(env, others, result)
        elif case in crash:
            ok = crash_case(env, others, result, case.removeprefix("crash-"), crash[case])
        elif case.startswith("loss-") and case != "loss-during-stop":
            ok = loss_case(env, others, result, case.removeprefix("loss-"))
        elif case == "deadline-while-down":
            ok = case_deadline_while_down(env, others, result)
        elif case == "cancel-while-down":
            ok = case_cancel_while_down(env, others, result)
        elif case.startswith("trigger-"):
            ok = case_trigger(env, others, result, case.removeprefix("trigger-").replace("-", "_"))
        elif case == "deadline-polling":
            ok = case_deadline_polling(env, others, result)
        elif case == "root-exit-descendants":
            ok = case_root_exit_descendants(env, others, result)
        elif case == "root-exit-child-finishes":
            ok = case_root_exit_child_finishes(env, others, result)
        elif case == "stale-boot":
            ok = case_stale_boot(env, others, result)
        elif case.startswith("wall-clock-"):
            ok = case_wall_clock(env, others, result, 3600 if case.endswith("forward") else -3600)
        elif case == "sleep-resume":
            ok = case_sleep_resume(env, others, result)
        elif case in ("helper-bad-profile", "helper-missing-actor"):
            ok = case_helper(env, others, result, "supervisor-" + case.removeprefix("helper-"))
        elif case in ("helper-scanner-missing", "cleanup-unconfirmed"):
            ok = case_stop_failure(env, others, result, {"helper-scanner-missing": "supervisor-scanner-missing",
                                                         "cleanup-unconfirmed": "supervisor-scanner-unconfirmed"}[case])
        elif case in ("pressure-flood", "channels-probe", "ipc-malformed", "ipc-stale", "journal-full-before-launch",
                      "journal-failure-after-launch", "journal-corrupt", "journal-torn-tail", "effects-separate"):
            ok = globals()["case_" + case.replace("-", "_")](env, others, result)
        else:
            ok = case_loss_during_stop(env, others, result)
        result["verdict"] = "PASS" if ok else "NO-GO"
    except Exception as exc:
        result["error"] = repr(exc)
    finally:
        for pid in env.supervisor_pids() + env.pids:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        env.run.domains.extend(env.domains())
        result["cleanup"] = env.run.cleanup()
        for name in ("journal.jsonl", "ledger.json"):
            if (env.home / name).exists():
                shutil.copy2(env.home / name, out / name)
        for log in env.home.glob("supervisor-*.log"):
            shutil.copy2(log, out / log.name)
        if not result["cleanup"]["confirmed"]:
            result["candidate_verdict"], result["verdict"] = result["verdict"], "HARNESS_LIMITED"
        for path in list(out.rglob("*")):
            if path.is_file() and path.stat().st_size > 1024 * 1024:
                write_json(path.with_name(path.name + ".digest.json"),
                           {"bytes": path.stat().st_size, "sha256": digest(path)})
                path.unlink()
        result["compressed_logs"] = compress_logs(out)
        write_json(out / "result.json", result)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--case", choices=("all", *CASES, *OPERATOR_CASES), nargs="+", default=["all"])
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    out = (args.output or REPO / ".scratch/seatbelt-supervisor/validation/s03" / ("run-" + stamp)).resolve()
    out.mkdir(parents=True)
    work = Path(tempfile.mkdtemp(prefix="rushdino-s03-", dir="/private/tmp"))
    sources = out / "sources"
    sources.mkdir()
    for path in [*HERE.glob("*.py"), HERE.parent / "membership" / "label_scan.c", HERE.parent / "membership" / "label_workload.c",
                 HERE.parent / "membership" / "support.py"]:
        shutil.copy2(path, sources / path.name)
    manifest = {"gate": "S03 separate Supervisor", "s02_base": S02_BASE,
                "sources": {p.name: digest(p) for p in sorted(sources.iterdir())},
                "host": {"macos": platform.mac_ver()[0], "machine": platform.machine(),
                         "build": subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip()},
                "limits": {"stop_seconds": STOP_BOUND, "observe_seconds": OBSERVE_SECONDS, "heartbeat_seconds": 2,
                           "absent_seconds": 6, "grace_seconds": 0},
                "replay": ["python3", str(HERE / "run_fault_suite.py"), *sys.argv[1:]], "results": [],
                "package": json.loads(Path(PACKAGE).read_text()) if PACKAGE else None}
    for case in CASES if "all" in args.case else args.case:
        result = execute(case, out / case, work / case)
        manifest["results"].append({"case": case, "verdict": result["verdict"],
                                    "cleanup": result["cleanup"]["confirmed"], "evidence": case + "/result.json"})
        write_json(out / "manifest.json", manifest)
        print(json.dumps({"case": case, "verdict": result["verdict"], "error": result.get("error")}), flush=True)
    verdicts = [r["verdict"] for r in manifest["results"]]
    manifest["decision"] = ("PASS" if all(v == "PASS" for v in verdicts) else
                            "NO-GO" if "NO-GO" in verdicts else "HARNESS_LIMITED")
    write_json(out / "manifest.json", manifest)
    (out / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.relative_to(out)}\n" for p in sorted(out.rglob("*"))
                                            if p.is_file() and p.name != "SHA256SUMS"))
    if all(r["cleanup"] for r in manifest["results"]):
        shutil.rmtree(work)
    print(json.dumps({"decision": manifest["decision"], "evidence": str(out)}))
    return 0 if manifest["decision"] == "PASS" else 1


if __name__ == "__main__":
    sys.exit(main())
