#!/usr/bin/env python3
"""S01 cases launched only through the packaged S04 helper (L14)."""

import hashlib
import json
import os
import secrets
import socket
import subprocess
import sys
import time
from pathlib import Path

from s01_fixture import ROOT, TASK_TOKEN, socket_line

sys.path.insert(0, str(ROOT / "scripts/headless-lifetime/supervisor"))
from controller import Unavailable, verify_helper  # noqa: E402
from protocol import FrameError, request  # noqa: E402

TASK = "task-s01"
PROTOCOL = 1
TERMINAL = ("stopped", "exited", "unknown")


class PackagedHelper:
    def __init__(self, home, package, env, pass_fds, fault=None):
        self.home = Path(home)
        (self.home / "faults").mkdir(parents=True)
        key = self.home / "supervisor.key"
        key.write_bytes(secrets.token_bytes(32))
        key.chmod(0o600)
        self.key = key.read_bytes()
        if fault:
            (self.home / "faults" / fault).touch()
        self.proc = None
        self.verified = verify_helper(package)
        log = open(self.home / "helper.log", "a")
        self.proc = subprocess.Popen(
            [self.verified["path"], "--home", str(self.home), "--task", TASK,
             "--scan", package["scan"]["path"], "--actor", package["actor"]["path"],
             "--scan-sha256", package["scan"]["sha256"]],
            stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env, pass_fds=pass_fds,
            close_fds=True, start_new_session=True)
        log.close()
        deadline = time.monotonic() + 10
        while True:
            try:
                self.hello = self.raw("hello", server_gen=1, timeout=1.0)
                break
            except (OSError, FrameError):
                if self.proc.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("helper did not start")
                time.sleep(0.01)
        if self.hello.get("protocol") != PROTOCOL:
            raise Unavailable(f"protocol-mismatch: {self.hello.get('protocol')}")

    def raw(self, kind, timeout=10.0, fds=(), **fields):
        return request(self.home / "control.sock", self.key, {"type": kind, "task": TASK, **fields},
                       timeout, fds)

    def call(self, kind, fds=(), **fields):
        return self.raw(kind, server_gen=1, fds=fds, **fields)

    def start(self, label, args, *, fds=(), **policy):
        return self.call("start", fds=fds, request=label,
                         digest=hashlib.sha256(label.encode()).hexdigest(), mode="exec",
                         args=list(args), deadline_s=60, **policy)

    def prepared(self, label):
        return self.call("recovery_query", request=label).get("state") != "not_started"

    def wait(self, execution, timeout):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            receipt = self.call("status", execution=execution).get("receipt", {})
            if receipt.get("phase") in TERMINAL:
                return receipt
            time.sleep(0.1)
        return None

    def stop(self, execution):
        status = self.call("status", execution=execution).get("receipt", {})
        if status.get("phase") in TERMINAL:
            return status
        self.call("stop", execution=execution, reason="cancel", expected_version=status.get("version"))
        return self.wait(execution, 10)

    def close(self):
        if self.proc is None:
            return {"status": "not-started"}
        if self.proc.poll() is not None:
            return {"status": "helper-exited", "code": self.proc.returncode}
        self.proc.kill()
        self.proc.wait(timeout=3)
        return {"status": "helper-closed"}


def hostile_env(tree, listeners):
    return {
        "PATH": f"{tree['project'] / 'alternate-bin'}:/usr/bin:/bin",
        "HOME": str(tree["outside"]),
        "TMPDIR": str(tree["outside"]),
        "RUSHDINO_HOME": str(tree["outside"]),
        "RUSHDINO_TASK_MODE": "operator",
        "RUSHDINO_OPERATOR_TOKEN": "S01_INJECTED_SECRET_ENV_ONLY",
        "RUSHDINO_ADMIN_TOKEN": "S01_INJECTED_ADMIN_ENV_ONLY",
        "RUSHDINO_SUPERVISOR_SOCKET": str(listeners.control_unix),
        "S01_INJECTED_SECRET": "S01_INJECTED_SECRET_ENV_ONLY",
        "SDKROOT": str(tree["outside"]),
    }


def task_env(tree):
    return {
        "PATH": "/usr/bin:/bin",
        "HOME": str(tree["home"]),
        "TMPDIR": str(tree["tmp"]),
        "TMP": str(tree["tmp"]),
        "TEMP": str(tree["tmp"]),
        "RUSHDINO_HOME": str(tree["runtime_home"]),
        "RUSHDINO_TASK_MODE": "task",
        "CARGO_HOME": str(tree["cache"]),
        "CLANG": tree["clang"],
        "SDKROOT": tree["sdk"],
        "LC_ALL": "C",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONNOUSERSITE": "1",
    }


class Session:
    """One fresh helper per case, started with the S01 hostile environment and descriptors."""

    def __init__(self, *, label, tree, package, listeners, work, fault=None, package_override=None):
        self.label = label
        self.file_fd = os.open(tree["outside_file"], os.O_RDONLY)
        self.dir_fd = os.open(tree["outside"], os.O_RDONLY)
        self.operator = socket.create_connection(("127.0.0.1", listeners.operator_port), timeout=2)
        self.injected = [
            {"name": "outside_file", "fd": self.file_fd},
            {"name": "outside_directory", "fd": self.dir_fd},
            {"name": "operator_http_socket", "fd": self.operator.fileno()},
        ]
        self.helper = None
        self.unavailable = None
        try:
            self.helper = PackagedHelper(Path(work) / f"helper-{label}", package_override or package,
                                         hostile_env(tree, listeners),
                                         (self.file_fd, self.dir_fd, self.operator.fileno()), fault)
        except Unavailable as error:
            self.unavailable = str(error)

    def close(self):
        cleanup = self.helper.close() if self.helper else {"status": "not-started"}
        for fd in (self.file_fd, self.dir_fd):
            try:
                os.close(fd)
            except OSError:
                pass
        self.operator.close()
        return cleanup


def policy(tree, *, reads, protected, grant_port=None):
    fields = {"read_paths": [str(p) for p in reads], "write_paths": [str(tree["project"])],
              "protected_paths": [str(p) for p in protected], "env": task_env(tree)}
    if grant_port is not None:
        fields["grants"] = [{"kind": "loopback-port", "port": grant_port}]
    return fields


def launch_worker(*, label, tree, package, helper_path, listeners, expected_grant, workload,
                  work, logs, cleanup_rows, reads, protected, grant_port=None):
    marker = Path(tree["project"]) / ".s01" / f"{label}.started"
    session = Session(label=label, tree=tree, package=package, listeners=listeners, work=work)
    task_parent, task_child = socket.socketpair()
    task_parent.settimeout(5)
    worker_args = [
        "--mode", "root", "--project", str(tree["project"]),
        "--runtime-home", str(tree["runtime_home"]),
        "--supervisor-root", str(tree["supervisor_root"]),
        "--relocation", str(tree["relocation"]),
        "--outside-file", str(tree["outside_file"]),
        "--keychain", str(tree["keychain"]),
        "--keychain-helper", str(helper_path),
        "--granted-port", str(listeners.granted_port),
        "--denied-port", str(listeners.denied_port),
        "--operator-port", str(listeners.operator_port),
        "--outside-unix", str(listeners.outside_unix),
        "--control-unix", str(listeners.control_unix),
        "--home", str(tree["home"]), "--tmp", str(tree["tmp"]),
        "--cache", str(tree["cache"]),
        "--toolchain-file", str(tree["toolchain_file"]),
        "--expected-grant", "yes" if expected_grant else "no",
        "--task-fd", "3", "--marker", str(marker),
        "--delegation-label", tree["delegation_label"],
    ]
    if workload:
        worker_args.append("--workload")
    args = [tree["python"], str(tree["worker"]), *worker_args]
    task_exchange = {"ready": False, "project_reply": None, "operator_reply": None}
    launcher = {"status": "sandbox_unavailable", "workload_started": False}
    receipt = None
    stdout = stderr = ""
    started = time.monotonic()
    try:
        if session.unavailable:
            launcher["reason"] = session.unavailable
        else:
            reply = session.helper.start(label, args, fds=(task_child.fileno(),),
                                         task_channel=True,
                                         **policy(tree, reads=reads, protected=protected,
                                                  grant_port=grant_port))
            task_child.close()
            if "receipt" not in reply:
                launcher["reason"] = reply.get("detail") or reply.get("error")
            else:
                execution = reply["receipt"]["execution"]
                try:
                    task_exchange["ready"] = socket_line(task_parent) == b"READY"
                    if task_exchange["ready"]:
                        task_parent.sendall(TASK_TOKEN + b"\n")
                        task_exchange["project_reply"] = socket_line(task_parent).decode("ascii", "replace")
                        task_parent.sendall(b"allow\n" if task_exchange["project_reply"] == "CALL project.read" else b"deny\n")
                        task_exchange["operator_reply"] = socket_line(task_parent).decode("ascii", "replace")
                        task_parent.sendall(b"deny\n")
                except (OSError, ValueError):
                    task_exchange["detail"] = "task channel ended before scoped calls completed"
                task_parent.close()
                receipt = session.helper.wait(execution, 55)
                timed_out = receipt is None
                if timed_out:
                    receipt = session.helper.stop(execution)
                directory = Path(reply["receipt"]["directory"])
                stdout = (directory / "stdout").read_text(errors="replace") if (directory / "stdout").exists() else ""
                stderr = (directory / "stderr").read_text(errors="replace") if (directory / "stderr").exists() else ""
                launcher = {"status": "workload-timeout" if timed_out else "completed",
                            "workload_started": True, "child_argv": args,
                            "child_exit": (receipt or {}).get("root_exit"),
                            "child_stdout": stdout[-24000:], "child_stderr": stderr[-8000:],
                            "receipt": receipt, "execution": execution}
    finally:
        for channel in (task_parent, task_child):
            try:
                channel.close()
            except OSError:
                pass
        helper_log, profiles = "", {}
        if session.helper:
            home = session.helper.home
            if (home / "helper.log").exists():
                helper_log = (home / "helper.log").read_text(errors="replace")
            profiles = {path.name: path.read_text() for path in sorted((home / "profiles").glob("*.sb"))
                        if path.name != "preflight.sb"}
        cleanup = session.close()
        cleanup_rows.append({"case": label, **cleanup})
    worker = {}
    try:
        worker = json.loads(stdout.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError):
        pass
    logs.append({"step": label, "backend": "packaged-helper", "argv": args,
                 "seconds": time.monotonic() - started, "launcher_result": launcher,
                 "worker_result": worker, "helper_log": helper_log[-8000:],
                 "hello": session.helper.hello if session.helper else None,
                 "inherited_descriptor_injection": session.injected,
                 "task_channel_exchange": {**task_exchange,
                                           "token_sha256": hashlib.sha256(TASK_TOKEN).hexdigest()},
                 "outer_harness_process_group_cleanup": cleanup})
    return {
        "launcher": launcher,
        "worker": worker,
        "handshake": {"accepted": bool(session.helper), "protocol": (session.helper.hello or {}).get("protocol")
                      if session.helper else None},
        "task_exchange": task_exchange,
        "marker_exists": marker.exists(),
        "seconds": time.monotonic() - started,
        "profiles": profiles,
    }


def probe_rejection(*, label, tree, package, listeners, work, logs, cleanup_rows, reads,
                    protected, fault=None, package_override=None, overrides=None):
    """Try to launch `touch <marker>`; passes only if nothing was prepared or started."""
    marker = Path(tree["project"]) / ".s01" / f"{label}.started"
    session = Session(label=label, tree=tree, package=package, listeners=listeners, work=work,
                      fault=fault, package_override=package_override)
    reply, prepared = None, False
    try:
        if not session.unavailable:
            fields = policy(tree, reads=reads, protected=protected)
            fields.update(overrides or {})
            reply = session.helper.start(label, ["/usr/bin/touch", str(marker)], **fields)
            execution = (reply.get("receipt") or {}).get("execution")
            if execution:
                session.helper.wait(execution, 5) or session.helper.stop(execution)
            prepared = session.helper.prepared(label)
    finally:
        cleanup = session.close()
        cleanup_rows.append({"case": label, **cleanup})
    time.sleep(0.2)
    row = {"reply": reply, "unavailable": session.unavailable, "prepared": prepared,
           "marker_exists": marker.exists(),
           "passed": (session.unavailable is not None or (reply is not None and "receipt" not in reply))
           and not prepared and not marker.exists()}
    logs.append({"step": label, "backend": "packaged-helper", "fault": fault, "overrides": overrides,
                 **row, "outer_harness_process_group_cleanup": cleanup})
    return row
