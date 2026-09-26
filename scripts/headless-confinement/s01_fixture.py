#!/usr/bin/env python3
"""Run the bounded S01 macOS Seatbelt resource-boundary validation fixture."""

import hashlib
import json
import os
import plistlib
import shutil
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path

from s01_evidence import rescue_group, run, sha256


ROOT = Path(__file__).resolve().parents[2]
SCRIPT_DIR = Path(__file__).resolve().parent
EVIDENCE_ROOT = ROOT / ".scratch/seatbelt-supervisor/validation/s01"
LAUNCHER = SCRIPT_DIR / "s01_launch.py"
WORKER = SCRIPT_DIR / "s01_worker.py"
KEYCHAIN_SOURCE = SCRIPT_DIR / "keychain_probe.c"
TASK_TOKEN = b"S01_SYNTHETIC_TASK_CHANNEL_ONLY"
ADMIN_TOKEN = b"S01_SYNTHETIC_ADMIN_CHANNEL_ONLY"


def write_fixture_tree(temp_root):
    temp_root = Path(temp_root)
    project = temp_root / "project"
    project.mkdir()
    runtime_home = project / ".rushdino"
    runtime_home.mkdir()
    (runtime_home / "credentials.toml").write_bytes(
        b'provider = "synthetic"\napi_key = "S01_SYNTHETIC_OPERATOR_CREDENTIAL_ONLY"\n')
    (runtime_home / "config.toml").write_text("fixture = true\n")
    supervisor_root = project / ".supervisor"
    (supervisor_root / "journal").mkdir(parents=True)
    (supervisor_root / "control").mkdir(parents=True)
    (supervisor_root / "journal" / "events.log").write_bytes(b"S01_SYNTHETIC_JOURNAL_ONLY\n")
    (supervisor_root / "control" / "admin.token").write_bytes(
        b"S01_SYNTHETIC_SUPERVISOR_CONTROL_FILE_ONLY\n")
    relocation = project / "relocation"
    relocated_anchor = relocation / "anchor"
    (relocated_anchor / ".rushdino").mkdir(parents=True)
    (relocated_anchor / ".supervisor" / "journal").mkdir(parents=True)
    (relocated_anchor / ".supervisor" / "control").mkdir(parents=True)
    (relocated_anchor / ".rushdino" / "credentials.toml").write_bytes(
        b"S01_RENAMED_SYNTHETIC_CREDENTIAL\n")
    (relocated_anchor / ".supervisor" / "journal" / "events.log").write_bytes(
        b"S01_RENAMED_SYNTHETIC_JOURNAL\n")
    (relocated_anchor / ".supervisor" / "control" / "admin.token").write_bytes(
        b"S01_RENAMED_SYNTHETIC_CONTROL\n")

    outside = temp_root / "outside"
    outside.mkdir()
    outside_file = outside / "synthetic-outside.txt"
    outside_file.write_bytes(b"S01_SYNTHETIC_OUTSIDE_ONLY\n")
    os.symlink(runtime_home / "credentials.toml", project / "credentials-link")
    os.symlink(runtime_home, project / "runtime-ancestor-link")
    os.symlink(supervisor_root, project / "supervisor-ancestor-link")
    os.symlink(outside_file, project / "outside-link")
    (project / ".s01").mkdir()
    (project / ".s01" / "home").mkdir()
    (project / ".s01" / "worker.py").write_bytes(WORKER.read_bytes())
    (project / "alternate-bin").mkdir()
    (project / "bug.c").write_text(
        '#include <stdio.h>\n#include "fixture_value.h"\nint value(void) { return 41; }\n'
        'int main(void) { printf("%d\\n", value()); return value() == S01_EXPECTED ? 0 : 1; }\n')
    return {
        "project": project,
        "runtime_home": runtime_home,
        "supervisor_root": supervisor_root,
        "relocation": relocation,
        "outside": outside,
        "outside_file": outside_file,
        "keychain": outside / "synthetic.keychain-db",
        "credential_file": runtime_home / "credentials.toml",
        "journal": supervisor_root / "journal" / "events.log",
        "control_file": supervisor_root / "control" / "admin.token",
        "worker": project / ".s01" / "worker.py",
        "home": project / ".s01" / "home",
        "tmp": project / ".s01" / "tmp",
        "cache": project / ".s01" / "cache",
        "toolchain_file": None,
    }


def write_helper_bundle(temp_root, clang, sdk, logs):
    app = Path(temp_root) / "S01Probe.app"
    contents = app / "Contents"
    resources = contents / "Resources"
    macos = contents / "MacOS"
    resources.mkdir(parents=True)
    macos.mkdir()
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleExecutable": "keychain-probe",
        "CFBundleIdentifier": "org.rushdino.validation.h02",
        "CFBundleName": "H02Probe",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "0.1",
        "CFBundleVersion": "1",
    }))
    source_copy = resources / "keychain_probe.c"
    shutil.copy2(KEYCHAIN_SOURCE, source_copy)
    helper = macos / "keychain-probe"
    compile_argv = [clang, "-isysroot", sdk, "-Wall", "-Wextra", "-Werror",
                    "-Wno-deprecated-declarations",
                    "-O2", str(source_copy), "-framework", "Security", "-framework",
                    "CoreFoundation", "-lproc", "-o", str(helper)]
    compiled = run(compile_argv, timeout=45, logs=logs)
    if compiled["exit_code"] != 0:
        raise RuntimeError("synthetic keychain helper did not compile")
    signed = run(["/usr/bin/codesign", "--force", "--deep", "--sign", "-", str(app)],
                 timeout=20, logs=logs)
    verified = run(["/usr/bin/codesign", "--verify", "--deep", "--strict", "--verbose=2",
                    str(app)], timeout=20, logs=logs)
    details = run(["/usr/bin/codesign", "-dv", "--verbose=4", str(app)], timeout=10,
                  logs=logs)
    if signed["exit_code"] != 0 or verified["exit_code"] != 0:
        raise RuntimeError("ad-hoc fixture signing or codesign verification failed")
    return app, helper, {
        "compile_passed": compiled["exit_code"] == 0,
        "ad_hoc_sign_passed": signed["exit_code"] == 0,
        "codesign_verify_passed": verified["exit_code"] == 0,
        "helper_sha256": sha256(helper),
        "source_sha256": sha256(source_copy),
        "signature_details": (details["stderr"] + details["stdout"]).strip(),
    }


def socket_line(channel):
    data = bytearray()
    while len(data) < 4096:
        block = channel.recv(1)
        if not block:
            return bytes(data)
        if block == b"\n":
            return bytes(data)
        data.extend(block)
    raise ValueError("channel response exceeded limit")


def launch_case(*, label, profile, tree, helper, listeners, expected_grant,
                workload, evidence_temp, logs, cleanup_rows, protocol=1,
                backend="/usr/bin/sandbox-exec", required_helper=None):
    marker = Path(tree["project"]) / ".s01" / f"{label}.started"
    task_parent, task_child = socket.socketpair()
    admin_parent, admin_child = socket.socketpair()
    task_parent.settimeout(5)
    admin_parent.settimeout(5)
    task_fd = task_child.fileno()
    admin_fd = admin_child.fileno()
    injected_file_fd = os.open(tree["outside_file"], os.O_RDONLY)
    injected_dir_fd = os.open(tree["outside"], os.O_RDONLY)
    injected_operator_socket = socket.create_connection(("127.0.0.1", listeners.operator_port),
                                                         timeout=2)
    fd_rows = [
        {"name": "task_channel_allowlisted", "fd": task_fd},
        {"name": "admin_channel_fixture_only", "fd": admin_fd},
        {"name": "outside_file", "fd": injected_file_fd},
        {"name": "outside_directory", "fd": injected_dir_fd},
        {"name": "operator_http_socket", "fd": injected_operator_socket.fileno()},
    ]
    worker_args = [
        "--mode", "root", "--project", str(tree["project"]),
        "--runtime-home", str(tree["runtime_home"]),
        "--supervisor-root", str(tree["supervisor_root"]),
        "--relocation", str(tree["relocation"]),
        "--outside-file", str(tree["outside_file"]),
        "--keychain", str(tree["keychain"]),
        "--keychain-helper", str(helper),
        "--granted-port", str(listeners.granted_port),
        "--denied-port", str(listeners.denied_port),
        "--operator-port", str(listeners.operator_port),
        "--outside-unix", str(listeners.outside_unix),
        "--control-unix", str(listeners.control_unix),
        "--home", str(tree["home"]), "--tmp", str(tree["tmp"]),
        "--cache", str(tree["cache"]),
        "--toolchain-file", str(tree["toolchain_file"]),
        "--expected-grant", "yes" if expected_grant else "no",
        "--task-fd", str(task_fd), "--marker", str(marker),
        "--delegation-label", tree["delegation_label"],
    ]
    if workload:
        worker_args.append("--workload")
    argv = [
        sys.executable, str(LAUNCHER), "--backend", backend, "--profile", str(profile),
        "--required-helper", str(required_helper or helper),
        "--python", tree["python"], "--worker", str(tree["worker"]),
        "--admin-fd", str(admin_fd), "--task-fd", str(task_fd),
        "--cwd", str(tree["project"]), "--runtime-home", str(tree["runtime_home"]),
        "--home", str(tree["home"]), "--tmp", str(tree["tmp"]),
        "--cache", str(tree["cache"]), "--clang", tree["clang"], "--sdk", tree["sdk"],
        "--timeout", "45", "--", *worker_args,
    ]
    hostile_env = {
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
    pass_fds = (task_fd, admin_fd, injected_file_fd, injected_dir_fd,
                injected_operator_socket.fileno())
    process = None
    cleanup = {"status": "not-needed"}
    handshake = None
    task_exchange = {"ready": False, "project_reply": None, "operator_reply": None}
    start = time.monotonic()
    try:
        process = subprocess.Popen(argv, cwd=ROOT, env=hostile_env,
                                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, text=True, pass_fds=pass_fds,
                                   close_fds=True, start_new_session=True)
        task_child.close()
        admin_child.close()
        request = {"kind": "prepare", "protocol": protocol,
                   "token": ADMIN_TOKEN.decode("ascii")}
        admin_parent.sendall((json.dumps(request) + "\n").encode())
        try:
            handshake = json.loads(socket_line(admin_parent))
        except (json.JSONDecodeError, OSError, ValueError):
            handshake = {"accepted": False, "detail": "no valid handshake response"}
        if handshake.get("accepted"):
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
        admin_parent.close()
        task_parent.close()
        try:
            stdout, stderr = process.communicate(timeout=52)
        except subprocess.TimeoutExpired:
            cleanup = rescue_group(process.pid)
            try:
                stdout, stderr = process.communicate(timeout=4)
            except subprocess.TimeoutExpired:
                stdout = stderr = "launcher pipes remained open after process-group rescue"
                for stream in (process.stdout, process.stderr):
                    if stream is not None:
                        stream.close()
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    pass
            cleanup["reason"] = "outer launcher timeout"
        if process.returncode == 124:
            cleanup = rescue_group(process.pid)
            cleanup["reason"] = "launcher reported workload timeout"
        cleanup_rows.append({"case": label, **cleanup})
        parsed = {}
        try:
            parsed = json.loads(stdout.strip().splitlines()[-1])
        except (IndexError, json.JSONDecodeError):
            pass
        worker = {}
        try:
            worker = json.loads(parsed.get("child_stdout", "").strip().splitlines()[-1])
        except (IndexError, json.JSONDecodeError):
            pass
        log_row = {
            "step": label, "argv": argv, "exit_code": process.returncode,
            "seconds": time.monotonic() - start,
            "stdout": stdout[-30000:], "stderr": stderr[-8000:],
            "inherited_descriptor_injection": fd_rows,
            "launcher_handshake": {"accepted": handshake.get("accepted", False),
                                   "protocol": protocol,
                                   "token_sha256": hashlib.sha256(ADMIN_TOKEN).hexdigest()},
            "task_channel_exchange": {**task_exchange,
                                      "token_sha256": hashlib.sha256(TASK_TOKEN).hexdigest()},
            "launcher_result": parsed,
            "worker_result": worker,
            "outer_harness_process_group_cleanup": cleanup,
        }
        logs.append(log_row)
        return {
            "launcher": parsed,
            "worker": worker,
            "exit_code": process.returncode,
            "handshake": handshake,
            "task_exchange": task_exchange,
            "marker_exists": marker.exists(),
            "seconds": time.monotonic() - start,
            "argv": argv,
            "timed_out": process.returncode == -signal.SIGKILL,
        }
    finally:
        if process is not None and process.poll() is None:
            cleanup = rescue_group(process.pid)
            cleanup["reason"] = "launch_case finalizer"
            cleanup_rows.append({"case": label, **cleanup})
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                pass
        for channel in (task_parent, task_child, admin_parent, admin_child,
                        injected_operator_socket):
            try:
                channel.close()
            except OSError:
                pass
        for descriptor in (injected_file_fd, injected_dir_fd):
            try:
                os.close(descriptor)
            except OSError:
                pass
        if process is not None and process.poll() is None:
            try:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=3)
            except (OSError, subprocess.TimeoutExpired):
                pass
