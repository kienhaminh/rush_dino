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
sys.path.insert(0, str(HERE.parent / "label"))
sys.path.insert(0, str(HERE))
from gate2_support import REPO, Run, compress_logs, digest, effect, write_json  # noqa: E402
from protocol import canonical, request  # noqa: E402

S02_BASE = "264a12f"
STOP_BOUND = 5.0
OBSERVE_SECONDS = 5.0
TASK = "task-a"
CASES = ("idempotency", "crash-controller-before-intent", "crash-supervisor-before-prepare",
         "crash-supervisor-after-prepare", "crash-supervisor-after-spawn", "crash-controller-after-reply",
         "loss-controller", "loss-supervisor", "loss-combined", "deadline-while-down", "cancel-while-down",
         "loss-during-stop")


class Controller:
    def __init__(self, env):
        self.env = env
        self.proc = subprocess.Popen([sys.executable, str(HERE / "controller.py"), "--home", str(env.home),
                                      "--task", TASK, "--scan", str(env.run.scan), "--actor", str(env.run.actor)],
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
        return [{"name": r["nonce"], "directory": r["directory"], "label": r["label"], "control": r["control"]}
                for r in self.records("prepare")]

    def supervisor_pids(self):
        out = subprocess.run(["/usr/bin/pgrep", "-f", f"supervisor.py --home {self.home}"], capture_output=True,
                             text=True)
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
    if which == "controller":
        ok = ok and bool(absent) and info.get("supervisor_spawned") is None and not c["adopted"]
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
        result["compressed_logs"] = compress_logs(out)
        write_json(out / "result.json", result)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--case", choices=("all", *CASES), default="all")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    out = (args.output or REPO / ".scratch/seatbelt-supervisor/validation/s03" / ("slice1-" + stamp)).resolve()
    out.mkdir(parents=True)
    work = Path(tempfile.mkdtemp(prefix="rushdino-s03-", dir="/private/tmp"))
    sources = out / "sources"
    sources.mkdir()
    for path in [*HERE.glob("*.py"), HERE.parent / "label" / "label_scan.c", HERE.parent / "label" / "label_workload.c",
                 HERE.parent / "label" / "gate2_support.py"]:
        shutil.copy2(path, sources / path.name)
    manifest = {"gate": "S03 slice 1: launch transaction and owner-loss adoption", "s02_base": S02_BASE,
                "sources": {p.name: digest(p) for p in sorted(sources.iterdir())},
                "host": {"macos": platform.mac_ver()[0], "machine": platform.machine(),
                         "build": subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip()},
                "limits": {"stop_seconds": STOP_BOUND, "observe_seconds": OBSERVE_SECONDS, "heartbeat_seconds": 2,
                           "absent_seconds": 6, "grace_seconds": 0},
                "replay": ["python3", str(HERE / "s03.py"), *sys.argv[1:]], "results": []}
    for case in CASES if args.case == "all" else [args.case]:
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
