#!/usr/bin/env python3
"""Disposable S01 launch-boundary fixture; not a production Supervisor."""

import argparse
import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path


PROTOCOL_VERSION = 1
ADMIN_TOKEN = b"S01_SYNTHETIC_ADMIN_CHANNEL_ONLY"


def send_result(payload, code):
    print(json.dumps(payload, sort_keys=True), flush=True)
    return code


def recv_line(channel, limit=4096):
    data = bytearray()
    while len(data) < limit:
        chunk = channel.recv(1)
        if not chunk:
            raise ConnectionError("admin channel closed during prepare")
        if chunk == b"\n":
            return bytes(data)
        data.extend(chunk)
    raise ValueError("admin frame exceeds limit")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--backend", required=True)
    parser.add_argument("--required-helper", required=True)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--python", required=True)
    parser.add_argument("--worker", required=True)
    parser.add_argument("--admin-fd", required=True, type=int)
    parser.add_argument("--task-fd", required=True, type=int)
    parser.add_argument("--cwd", required=True)
    parser.add_argument("--runtime-home", required=True)
    parser.add_argument("--home", required=True)
    parser.add_argument("--tmp", required=True)
    parser.add_argument("--cache", required=True)
    parser.add_argument("--clang", required=True)
    parser.add_argument("--sdk", required=True)
    parser.add_argument("--timeout", type=float, default=45)
    args, worker_args = parser.parse_known_args()
    if worker_args and worker_args[0] == "--":
        worker_args = worker_args[1:]

    try:
        admin = socket.socket(fileno=args.admin_fd)
        admin.settimeout(4)
        request = json.loads(recv_line(admin))
        accepted = request.get("protocol") == PROTOCOL_VERSION \
            and request.get("token") == ADMIN_TOKEN.decode() \
            and request.get("kind") == "prepare"
        admin.sendall((json.dumps({"accepted": accepted, "protocol": PROTOCOL_VERSION}) + "\n").encode())
        admin.close()
    except Exception as error:
        return send_result({"status": "sandbox_unavailable", "reason": "admin-handshake",
                            "detail": type(error).__name__, "workload_started": False}, 78)

    if not accepted:
        return send_result({"status": "sandbox_unavailable", "reason": "protocol-mismatch",
                            "workload_started": False}, 78)

    backend = Path(args.backend)
    if not backend.is_file() or not os.access(backend, os.X_OK):
        return send_result({"status": "sandbox_unavailable", "reason": "backend-missing",
                            "workload_started": False}, 78)
    required_helper = Path(args.required_helper)
    if not required_helper.is_file() or not os.access(required_helper, os.X_OK):
        return send_result({"status": "sandbox_unavailable", "reason": "helper-missing",
                            "workload_started": False}, 78)
    if not Path(args.profile).is_file():
        return send_result({"status": "sandbox_unavailable", "reason": "profile-missing",
                            "workload_started": False}, 78)

    preflight_argv = [str(backend), "-f", args.profile, "/usr/bin/true"]
    started = time.monotonic()
    try:
        preflight = subprocess.run(preflight_argv, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   text=True, timeout=8, close_fds=True)
    except (OSError, subprocess.TimeoutExpired) as error:
        return send_result({"status": "sandbox_unavailable", "reason": "profile-preflight",
                            "detail": type(error).__name__, "workload_started": False,
                            "preflight_argv": preflight_argv,
                            "preflight_seconds": time.monotonic() - started}, 78)
    preflight_seconds = time.monotonic() - started
    if preflight.returncode != 0:
        return send_result({"status": "sandbox_unavailable", "reason": "profile-invalid",
                            "workload_started": False, "preflight_argv": preflight_argv,
                            "preflight_exit": preflight.returncode,
                            "preflight_stderr": preflight.stderr[-2000:],
                            "preflight_seconds": preflight_seconds}, 78)

    safe_env = {
        "PATH": "/usr/bin:/bin",
        "HOME": args.home,
        "TMPDIR": args.tmp,
        "TMP": args.tmp,
        "TEMP": args.tmp,
        "RUSHDINO_HOME": args.runtime_home,
        "RUSHDINO_TASK_MODE": "task",
        "CARGO_HOME": args.cache,
        "CLANG": args.clang,
        "SDKROOT": args.sdk,
        "LC_ALL": "C",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONNOUSERSITE": "1",
    }
    child_argv = [str(backend), "-f", args.profile, args.python, args.worker, *worker_args]
    started = time.monotonic()
    try:
        child = subprocess.Popen(child_argv, cwd=args.cwd, env=safe_env,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                 stderr=subprocess.PIPE, text=True, close_fds=True,
                                 pass_fds=(args.task_fd,))
        stdout, stderr = child.communicate(timeout=args.timeout)
    except subprocess.TimeoutExpired:
        try:
            child.terminate()
            child.wait(timeout=0.5)
        except subprocess.TimeoutExpired:
            child.kill()
            try:
                child.wait(timeout=1)
            except subprocess.TimeoutExpired:
                pass
        stdout = ""
        stderr = "child timed out; outer process-group cleanup owns descendants"
        for stream in (child.stdout, child.stderr):
            if stream is not None:
                stream.close()
        return send_result({"status": "workload-timeout", "reason": "fixture-timeout",
                            "workload_started": True, "child_argv": child_argv,
                            "child_exit": child.returncode, "child_stdout": stdout[-24000:],
                            "child_stderr": stderr[-8000:],
                            "preflight_argv": preflight_argv,
                            "preflight_seconds": preflight_seconds,
                            "workload_seconds": time.monotonic() - started,
                            "safe_environment_names": sorted(safe_env),
                            "passed_fds": [args.task_fd]}, 124)
    except OSError as error:
        return send_result({"status": "sandbox_unavailable", "reason": "launch-failed",
                            "detail": type(error).__name__, "workload_started": False,
                            "child_argv": child_argv}, 78)

    return send_result({"status": "completed", "workload_started": True,
                        "child_argv": child_argv, "child_exit": child.returncode,
                        "child_stdout": stdout[-24000:], "child_stderr": stderr[-8000:],
                        "preflight_argv": preflight_argv,
                        "preflight_seconds": preflight_seconds,
                        "workload_seconds": time.monotonic() - started,
                        "safe_environment_names": sorted(safe_env),
                        "passed_fds": [args.task_fd]}, child.returncode)


if __name__ == "__main__":
    sys.exit(main())
