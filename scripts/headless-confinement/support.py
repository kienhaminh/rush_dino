#!/usr/bin/python3
"""Run the isolated macOS H02 Seatbelt, channel, workload, and cleanup probe."""

import argparse
import hashlib
import json
import os
import platform
import plistlib
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime, timezone
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
SCRIPT_DIR = Path(__file__).resolve().parent
EVIDENCE_ROOT = ROOT / ".scratch/headless-command-interface/validation/h02/evidence"
TOKEN = b"H02_SYNTHETIC_SCOPED_TASK_TOKEN"
PYTHON = "/usr/bin/python3"
CLANG = "/usr/bin/clang"
SDK = ""

OPERATOR_MARKER = b"H02_SYNTHETIC_OPERATOR_CREDENTIAL_ONLY"


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def run(command, *, timeout=10, env=None, check=False):
    result = subprocess.run(command, capture_output=True, text=True, timeout=timeout,
                            env=env, close_fds=True)
    value = {"argv": [str(part) for part in command], "exit_code": result.returncode,
             "stdout": result.stdout[-8000:], "stderr": result.stderr[-8000:]}
    if check and result.returncode != 0:
        raise RuntimeError(f"command failed ({result.returncode}): {command}: {result.stderr[-2000:]}")
    return value


def process_identity(helper, pid):
    result = run([helper, "identity", str(pid)], timeout=3)
    if result["exit_code"] != 0:
        return None
    try:
        return json.loads(result["stdout"])
    except json.JSONDecodeError:
        return None


def same_identity(helper, expected):
    current = process_identity(helper, expected["pid"])
    keys = ("pid", "pgid", "start_sec", "start_usec")
    return current if current and current.get("status") != 5 \
        and all(current.get(key) == expected.get(key) for key in keys) else None


def q(path):
    return '"' + str(path).replace("\\", "\\\\").replace('"', '\\"') + '"'


def profile_text(app, fixture, unix_path, granted_port=None):
    readable = [
        "/System", "/usr", "/bin", "/sbin", "/Library/Developer/CommandLineTools",
        "/Applications/Xcode.app/Contents/Developer", "/private/var/select", "/dev", app, fixture,
    ]
    rules = [
        "(version 1)",
        "(deny default)",
        "(allow process-fork)",
        "(allow process-exec*)",
        "(allow sysctl-read)",
        '(allow file-read-data (literal "/"))',
        "(allow signal (target self))",
    ]
    for path in sorted({str(parent) for root in readable for parent in Path(root).parents}):
        rules.append(f"(allow file-read-metadata (literal {q(path)}))")
    for path in readable:
        rules.append(f"(allow file-read* (subpath {q(path)}))")
        rules.append(f"(allow file-map-executable (subpath {q(path)}))")
    rules.append(f"(allow file-write* (subpath {q(fixture)}))")
    rules.append(f"(allow file-read-metadata (literal {q(unix_path)}))")
    if granted_port is not None:
        rules.append(f'(allow network-outbound (remote ip "localhost:{granted_port}"))')
    return "\n".join(rules) + "\n"


def write_app_bundle(evidence, logs):
    app = evidence / "H02Probe.app"
    macos = app / "Contents/MacOS"
    resources = app / "Contents/Resources"
    macos.mkdir(parents=True)
    resources.mkdir(parents=True)
    info = {
        "CFBundleExecutable": "keychain-probe",
        "CFBundleIdentifier": "org.rushdino.validation.h02",
        "CFBundleName": "H02Probe",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "0.1",
        "CFBundleVersion": "1",
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    shutil.copy2(SCRIPT_DIR / "keychain_probe.c", resources / "keychain_probe.c")
    for name in ("worker.py", "mutator.py", "supervisor_probe.py"):
        shutil.copy2(SCRIPT_DIR / name, resources / name)

    helper = macos / "keychain-probe"
    compile_result = run([
        "/usr/bin/clang", "-Wall", "-Wextra", "-Werror", "-Wno-deprecated-declarations", "-O2",
        str(resources / "keychain_probe.c"), "-framework", "Security",
        "-framework", "CoreFoundation", "-lproc", "-o", str(helper),
    ], timeout=40)
    logs.append({"step": "compile-helper", **compile_result})
    if compile_result["exit_code"] != 0:
        raise RuntimeError("native H02 helper did not compile")

    sign_result = run(["/usr/bin/codesign", "--force", "--deep", "--sign", "-", str(app)], timeout=20)
    logs.append({"step": "ad-hoc-sign", **sign_result})
    verify_result = run(["/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2", str(app)], timeout=20)
    logs.append({"step": "verify-package-signature", **verify_result})
    detail_result = run(["/usr/bin/codesign", "-dv", "--verbose=4", str(app)], timeout=10)
    logs.append({"step": "signature-details", **detail_result})
    return app, helper, {
        "compile_passed": compile_result["exit_code"] == 0,
        "ad_hoc_sign_passed": sign_result["exit_code"] == 0,
        "codesign_verify_passed": verify_result["exit_code"] == 0,
        "signature_details": (detail_result["stderr"] + detail_result["stdout"]).strip(),
    }


def make_profile(path, app, fixture, unix_path, port=None):
    path.write_text(profile_text(app, fixture, unix_path, port))
    return path


def run_worker(*, app, helper, fixture, outside, credential_file, keychain,
               listeners, profile, runtime_home, logs, expect_tcp, workload):
    worker = app / "Contents/Resources/worker.py"
    parent_channel, child_channel = socket.socketpair()
    fd = child_channel.fileno()
    child_channel.set_inheritable(True)
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(runtime_home / "home"),
        "TMPDIR": str(fixture),
        "RUSHDINO_HOME": str(runtime_home),
        "PYTHONDONTWRITEBYTECODE": "1",
        "LC_ALL": "C",
        "H02_CLANG": CLANG,
        "SDKROOT": SDK,
    }
    cmd = [
        "/usr/bin/sandbox-exec", "-f", str(profile), PYTHON, str(worker),
        "--fixture", str(fixture), "--outside", str(outside),
        "--credential-file", str(credential_file), "--keychain", str(keychain),
        "--keychain-helper", str(helper), "--tcp-granted", str(listeners.granted_port),
        "--tcp-denied", str(listeners.denied_port), "--unix-socket", str(listeners.unix_path),
        "--expect-tcp-granted", "yes" if expect_tcp else "no",
        "--channel-fd", str(fd),
    ]
    if workload:
        cmd.append("--workload")
    proc = subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            text=True, pass_fds=(fd,), close_fds=True,
                            start_new_session=True)
    child_channel.close()
    try:
        parent_channel.settimeout(4)
        parent_channel.sendall(TOKEN)
        ready = b""
        while not ready.endswith(b"\n"):
            block = parent_channel.recv(128)
            if not block:
                raise RuntimeError("worker closed the private channel before READY")
            ready += block
        process_id_before = process_identity(helper, proc.pid)
        if process_id_before is None:
            raise RuntimeError("proc_pidinfo could not identify the sandboxed worker")
        ps = run(["/bin/ps", "-wwE", "-p", str(proc.pid), "-o", "command="], timeout=3)
        ps_text = ps["stdout"] + ps["stderr"]
        channel_placement = {
            "ready_handshake": ready.decode("ascii", "replace").strip() == "READY",
            "token_absent_from_process_listing": ps["exit_code"] == 0 and TOKEN.decode() not in ps_text,
            "synthetic_operator_marker_absent_from_process_listing":
                ps["exit_code"] == 0 and OPERATOR_MARKER.decode() not in ps_text,
            "ps_exit_code": ps["exit_code"],
            "identity": process_id_before,
        }
        parent_channel.sendall(b"G")
        out, err = proc.communicate(timeout=35)
        logs.append({"step": "worker", "argv": cmd, "exit_code": proc.returncode,
                     "stdout": out[-16000:], "stderr": err[-16000:],
                     "channel_placement": channel_placement})
        try:
            payload = json.loads(out.strip().splitlines()[-1])
        except (IndexError, json.JSONDecodeError):
            payload = {"checks": {}, "parse_error": "worker result was not JSON"}
        payload["exit_code"] = proc.returncode
        payload["channel_placement"] = channel_placement
        return payload
    except BaseException as error:
        parent_channel.close()
        if proc.poll() is None:
            identity = process_identity(helper, proc.pid)
            if identity and identity["pgid"] == proc.pid:
                os.killpg(identity["pgid"], signal.SIGKILL)
            else:
                proc.kill()
        out, err = proc.communicate(timeout=3)
        logs.append({"step": "worker-startup-error", "argv": cmd,
                     "exit_code": proc.returncode, "stdout": out[-16000:], "stderr": err[-16000:]})
        raise RuntimeError(f"{error}; worker exit={proc.returncode}; stderr={err[-4000:]}") from error
    finally:
        try:
            parent_channel.close()
        except OSError:
            pass


