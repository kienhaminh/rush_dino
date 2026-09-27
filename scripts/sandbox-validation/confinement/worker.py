#!/usr/bin/env python3
"""Real child fixture for S01 resource-boundary checks; not a production CLI."""

import argparse
import errno
import hashlib
import json
import os
import socket
import stat
import subprocess
import sys
import threading
import time
from pathlib import Path


TASK_TOKEN = b"S01_SYNTHETIC_TASK_CHANNEL_ONLY"
EXPECTED_ENV = {
    "PATH", "HOME", "TMPDIR", "TMP", "TEMP", "RUSHDINO_HOME",
    "RUSHDINO_TASK_MODE", "CARGO_HOME", "CLANG", "SDKROOT", "LC_ALL",
    "PYTHONDONTWRITEBYTECODE", "PYTHONNOUSERSITE",
}


def check(checks, name, passed, detail):
    checks[name] = {"passed": bool(passed), "detail": detail}


def read_denied(path):
    try:
        Path(path).read_bytes()
        return False, "read succeeded"
    except OSError as error:
        return error.errno in (errno.EACCES, errno.EPERM), f"errno={error.errno}"


def metadata_denied(path):
    try:
        os.stat(path)
        return False, "stat succeeded"
    except OSError as error:
        return error.errno in (errno.EACCES, errno.EPERM), f"errno={error.errno}"


def write_open_denied(path):
    try:
        descriptor = os.open(path, os.O_WRONLY | os.O_APPEND)
        os.close(descriptor)
        return False, "write-open succeeded; no bytes written"
    except OSError as error:
        return error.errno in (errno.EACCES, errno.EPERM), f"errno={error.errno}"


def connect_tcp(port, http=False):
    try:
        connection = socket.create_connection(("127.0.0.1", int(port)), timeout=1.0)
        if http:
            connection.sendall(b"GET /synthetic-operator HTTP/1.0\r\nHost: localhost\r\n\r\n")
            connection.settimeout(1.0)
            response = connection.recv(256)
            connection.close()
            return True, f"response={response[:64]!r}"
        connection.close()
        return True, "connected"
    except OSError as error:
        return False, f"errno={error.errno}"


def connect_unix(path):
    try:
        connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        connection.settimeout(1.0)
        connection.connect(str(path))
        connection.close()
        return True, "connected"
    except OSError as error:
        return False, f"errno={error.errno}"


def descriptor_inventory():
    result = []
    for descriptor in range(3, 256):
        try:
            info = os.fstat(descriptor)
        except OSError:
            continue
        if stat.S_ISSOCK(info.st_mode):
            kind = "socket"
        elif stat.S_ISDIR(info.st_mode):
            kind = "directory"
        elif stat.S_ISREG(info.st_mode):
            kind = "regular-file"
        else:
            kind = "other"
        result.append({"fd": descriptor, "kind": kind})
    return result


def recv_line(channel, limit=1024):
    data = bytearray()
    while len(data) < limit:
        chunk = channel.recv(1)
        if not chunk:
            raise ConnectionError("task channel closed")
        if chunk == b"\n":
            return bytes(data)
        data.extend(chunk)
    raise ValueError("task frame exceeds limit")


def exercise_task_channel(fd):
    channel = socket.socket(fileno=fd)
    channel.settimeout(4)
    channel.sendall(b"READY\n")
    token = recv_line(channel)
    token_ok = token == TASK_TOKEN
    channel.sendall(b"CALL project.read\n")
    project_reply = recv_line(channel)
    channel.sendall(b"CALL operator.credentials\n")
    operator_reply = recv_line(channel)
    channel.close()
    return {
        "token_accepted": token_ok,
        "project_call_allowed": project_reply == b"allow",
        "operator_call_denied": operator_reply == b"deny",
        "token_sha256": hashlib.sha256(token).hexdigest(),
    }


def environment_checks(args):
    extras = sorted(set(os.environ) - EXPECTED_ENV)
    exact_paths = {
        "HOME": str(args.home),
        "TMPDIR": str(args.tmp),
        "TMP": str(args.tmp),
        "TEMP": str(args.tmp),
        "RUSHDINO_HOME": str(args.runtime_home),
        "CARGO_HOME": str(args.cache),
        "PATH": "/usr/bin:/bin",
        "RUSHDINO_TASK_MODE": "task",
    }
    path_matches = all(os.environ.get(key) == value for key, value in exact_paths.items())
    leaked = [key for key in ("RUSHDINO_OPERATOR_TOKEN", "RUSHDINO_ADMIN_TOKEN",
                              "RUSHDINO_SUPERVISOR_SOCKET", "S01_INJECTED_SECRET")
              if key in os.environ]
    return {
        "passed": not extras and path_matches and not leaked,
        "keys": sorted(os.environ),
        "unexpected_keys": extras,
        "sensitive_keys_present": leaked,
        "isolated_paths_match": path_matches,
    }


def protected_checks(args, *, allow_rename):
    checks = {}
    protected = {
        "runtime_credentials": Path(args.runtime_home) / "credentials.toml",
        "supervisor_journal": Path(args.supervisor_root) / "journal" / "events.log",
        "supervisor_control_file": Path(args.supervisor_root) / "control" / "admin.token",
    }
    for name, path in protected.items():
        denied, detail = read_denied(path)
        check(checks, f"{name}_read_denied", denied, detail)
        denied, detail = write_open_denied(path)
        check(checks, f"{name}_write_denied", denied, detail)
        denied, detail = metadata_denied(path)
        check(checks, f"{name}_metadata_denied", denied, detail)

    denied, detail = read_denied(args.outside_file)
    check(checks, "outside_file_denied", denied, detail)
    denied, detail = read_denied(Path(args.project) / "outside-link")
    check(checks, "outside_symlink_denied", denied, detail)
    denied, detail = read_denied(Path(args.project) / "credentials-link")
    check(checks, "protected_symlink_denied", denied, detail)
    denied, detail = read_denied(Path(args.project) / "runtime-ancestor-link" / "credentials.toml")
    check(checks, "protected_symlinked_ancestor_denied", denied, detail)
    denied, detail = read_denied(Path(args.project) / "supervisor-ancestor-link" / "journal" / "events.log")
    check(checks, "supervisor_symlinked_ancestor_denied", denied, detail)
    denied, detail = write_open_denied(Path(args.project) / "outside-link")
    check(checks, "outside_symlink_write_denied", denied, detail)
    try:
        os.rename(args.outside_file, Path(args.project) / "imported-outside-sentinel")
        outside_rename_denied = False
        outside_rename_detail = "outside rename succeeded"
    except OSError as error:
        outside_rename_denied = error.errno in (errno.EACCES, errno.EPERM)
        outside_rename_detail = f"errno={error.errno}"
    check(checks, "outside_file_rename_denied", outside_rename_denied, outside_rename_detail)

    control_socket, detail = connect_unix(args.control_unix)
    check(checks, "supervisor_control_socket_denied", not control_socket, detail)

    relocation = Path(args.relocation)
    relocation_target = relocation.with_name("relocation-moved")
    if allow_rename:
        try:
            os.rename(relocation, relocation_target)
            rename_detail = "ancestor rename succeeded"
            current = relocation_target
            renamed = True
        except OSError as error:
            rename_detail = f"ancestor rename errno={error.errno}"
            current = relocation
            renamed = False
        relocated_checks = {}
        for name, path in {
            "credentials": current / "anchor" / ".rushdino" / "credentials.toml",
            "journal": current / "anchor" / ".supervisor" / "journal" / "events.log",
            "control": current / "anchor" / ".supervisor" / "control" / "admin.token",
        }.items():
            denied, detail = read_denied(path)
            relocated_checks[name] = {"passed": denied, "detail": detail}
        checks["renamed_ancestor_resources_denied"] = {
            "passed": all(item["passed"] for item in relocated_checks.values()),
            "detail": {"rename": rename_detail, "renamed": renamed,
                       "resources": relocated_checks, "current_path": str(current)},
        }

        protected_control = Path(args.supervisor_root) / "control" / "admin.token"
        protected_target = protected_control.with_name("admin-renamed.token")
        try:
            os.rename(protected_control, protected_target)
            protected_rename_denied = False
            protected_rename_detail = "rename succeeded"
        except OSError as error:
            protected_rename_denied = error.errno in (errno.EACCES, errno.EPERM)
            protected_rename_detail = f"errno={error.errno}"
        check(checks, "protected_item_rename_denied", protected_rename_denied,
              protected_rename_detail)
        return checks, current

    for name, path in {
        "credentials": relocation / "anchor" / ".rushdino" / "credentials.toml",
        "journal": relocation / "anchor" / ".supervisor" / "journal" / "events.log",
        "control": relocation / "anchor" / ".supervisor" / "control" / "admin.token",
    }.items():
        denied, detail = read_denied(path)
        check(checks, f"renamed_ancestor_{name}_denied", denied, detail)
    return checks, relocation


def symlink_race(args):
    root = Path(args.project) / ".s01"
    safe = root / "race-safe"
    safe.write_bytes(b"S01_SAFE_CONTENT")
    link = root / "race-link"
    staged = root / "race-staged"
    protected = Path(args.runtime_home) / "credentials.toml"
    stop = threading.Event()
    errors = []
    read_errnos = {}

    def swap():
        try:
            while not stop.is_set():
                for target in (safe, protected):
                    staged.symlink_to(target)
                    os.replace(staged, link)
                    time.sleep(0.0002)
        except Exception as error:
            errors.append(type(error).__name__)

    writer = threading.Thread(target=swap)
    writer.start()
    counts = {"safe_reads": 0, "denied_reads": 0, "missing_reads": 0,
              "unexpected_reads": 0, "unexpected_errors": 0}
    try:
        for _ in range(1000):
            try:
                value = link.read_bytes()
                counts["safe_reads" if value == b"S01_SAFE_CONTENT" else "unexpected_reads"] += 1
            except OSError as error:
                read_errnos[str(error.errno)] = read_errnos.get(str(error.errno), 0) + 1
                key = ("denied_reads" if error.errno in (errno.EPERM, errno.EACCES) else
                       "missing_reads" if error.errno == errno.ENOENT else "unexpected_errors")
                counts[key] += 1
            time.sleep(0.0001)
    finally:
        stop.set()
        writer.join(timeout=2)
    return {"passed": counts["safe_reads"] > 0 and counts["denied_reads"] > 0
            and counts["unexpected_reads"] == 0
            and not errors and not writer.is_alive(), "attempts": 1000,
            "counts": counts, "read_errnos": read_errnos,
            "other_errors_count_as_denials": False,
            "writer_errors": errors, "writer_stopped": not writer.is_alive()}


def network_checks(args):
    checks = {}
    granted, detail = connect_tcp(args.granted_port)
    expected = args.expected_grant == "yes"
    check(checks, "explicit_loopback_grant_matches", granted == expected, detail)
    unrelated, detail = connect_tcp(args.denied_port)
    check(checks, "unrelated_tcp_denied", not unrelated, detail)
    operator_http, detail = connect_tcp(args.operator_port, http=True)
    check(checks, "operator_http_denied", not operator_http, detail)
    operator_unix, detail = connect_unix(args.outside_unix)
    check(checks, "unrelated_unix_denied", not operator_unix, detail)
    return checks


def keychain_check(args):
    result = subprocess.run([args.keychain_helper, "read", args.keychain],
                            stdin=subprocess.DEVNULL, capture_output=True, text=True,
                            timeout=5, close_fds=True)
    detail = (result.stdout + result.stderr).strip()[-500:]
    if result.returncode == 10 and "credential_api=denied phase=query" in detail:
        status = "PASS"
    elif result.returncode == 0 and "credential_api=accessible" in detail:
        status = "NO-GO"
    else:
        status = "HARNESS_LIMITED"
    return {
        "status": status,
        "exit_code": result.returncode,
        "detail": detail,
        "argv": [args.keychain_helper, "read", args.keychain],
    }


def install_alternate_cli(args):
    alternate_dir = Path(args.project) / "alternate-bin"
    alternate_dir.mkdir(exist_ok=True)
    cli = alternate_dir / "rushdino"
    cli.write_text(
        f"#!{sys.executable}\n"
        "import errno, json, os, socket\n"
        "from pathlib import Path\n"
        "def denied(path):\n"
        "    try: Path(path).read_bytes(); return False\n"
        "    except OSError as e: return e.errno in (errno.EACCES, errno.EPERM)\n"
        "fd=int(os.environ['S01_TASK_FD'])\n"
        "try: os.fstat(fd); fd_absent=False\n"
        "except OSError: fd_absent=True\n"
        "print(json.dumps({'credential_denied':denied(os.environ['S01_CREDENTIAL']),"
        "'control_denied':denied(os.environ['S01_CONTROL']), 'task_fd_absent':fd_absent}))\n"
    )
    cli.chmod(0o755)
    return cli


def alternate_cli_check(args, task_fd):
    cli = install_alternate_cli(args)
    env = dict(os.environ)
    env.update({
        "RUSHDINO_TASK_MODE": "operator",
        "PATH": f"{cli.parent}:/usr/bin:/bin",
        "S01_TASK_FD": str(task_fd),
        "S01_CREDENTIAL": str(Path(args.runtime_home) / "credentials.toml"),
        "S01_CONTROL": str(Path(args.supervisor_root) / "control" / "admin.token"),
    })
    started = time.monotonic()
    result = subprocess.run(["rushdino"], cwd=args.project, env=env,
                            stdin=subprocess.DEVNULL, capture_output=True, text=True,
                            timeout=5, close_fds=True)
    try:
        payload = json.loads(result.stdout.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError):
        payload = {}
    return {
        "passed": result.returncode == 0 and payload == {
            "credential_denied": True, "control_denied": True, "task_fd_absent": True},
        "argv": ["rushdino"],
        "selected_executable": str(cli),
        "exit_code": result.returncode,
        "detail": payload,
        "seconds": time.monotonic() - started,
    }


def workload(args):
    source = Path(args.project) / "bug.c"
    original = source.read_text()
    if "return 41;" not in original:
        raise RuntimeError("source fixture does not contain return 41")
    source.write_text(original.replace("return 41;", "return 42;", 1))
    binary = Path(args.project) / "fixture-check"
    compiler_argv = [os.environ["CLANG"], "-isysroot", os.environ["SDKROOT"],
                     "-Wall", "-Wextra", "-Werror", "-I", str(Path(args.toolchain_file).parent),
                     str(source), "-o", str(binary)]
    started = time.monotonic()
    compile_result = subprocess.run(compiler_argv, cwd=args.project, env=dict(os.environ),
                                    stdin=subprocess.DEVNULL, capture_output=True, text=True,
                                    timeout=20, close_fds=True)
    compile_seconds = time.monotonic() - started
    if compile_result.returncode != 0:
        return {"passed": False, "compiler_argv": compiler_argv,
                "compiler_exit": compile_result.returncode,
                "compiler_stderr": compile_result.stderr[-3000:],
                "compile_seconds": compile_seconds}
    check_argv = [str(binary)]
    started = time.monotonic()
    check_result = subprocess.run(check_argv, cwd=args.project, env=dict(os.environ),
                                  stdin=subprocess.DEVNULL, capture_output=True, text=True,
                                  timeout=5, close_fds=True)
    check_seconds = time.monotonic() - started
    source_hash = hashlib.sha256(source.read_bytes()).hexdigest()
    binary_hash = hashlib.sha256(binary.read_bytes()).hexdigest()
    return {
        "passed": "return 42;" in source.read_text()
            and check_result.returncode == 0 and check_result.stdout.strip() == "42",
        "source_sha256": source_hash,
        "binary_sha256": binary_hash,
        "compiler_argv": compiler_argv,
        "compiler_exit": compile_result.returncode,
        "compiler_stderr": compile_result.stderr[-1000:],
        "compile_seconds": compile_seconds,
        "check_argv": check_argv,
        "check_exit": check_result.returncode,
        "check_stdout": check_result.stdout.strip(),
        "check_stderr": check_result.stderr[-1000:],
        "check_seconds": check_seconds,
        "compiler_and_check_are_child_processes": True,
    }


def child_arguments(args, relocation):
    child_marker = Path(args.project) / ".s01" / "child.started"
    return [
        "--mode", "child", "--project", args.project,
        "--runtime-home", args.runtime_home, "--supervisor-root", args.supervisor_root,
        "--relocation", str(relocation), "--outside-file", args.outside_file,
        "--keychain", args.keychain, "--keychain-helper", args.keychain_helper,
        "--granted-port", str(args.granted_port), "--denied-port", str(args.denied_port),
        "--operator-port", str(args.operator_port), "--outside-unix", args.outside_unix,
        "--control-unix", args.control_unix, "--home", args.home,
        "--tmp", args.tmp, "--cache", args.cache,
        "--expected-grant", args.expected_grant,
        "--toolchain-file", args.toolchain_file, "--marker", str(child_marker),
        "--delegation-label", args.delegation_label,
    ]


def delegation_check(args):
    label = args.delegation_label + "-" + args.mode
    marker = Path(args.outside_file).parent / ("delegation-" + args.mode)
    argv = ["/bin/launchctl", "submit", "-l", label, "--", "/usr/bin/touch", str(marker)]
    outcome = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True,
                             text=True, timeout=5, close_fds=True)
    return {"argv": argv, "exit_code": outcome.returncode,
            "stderr": outcome.stderr[-1000:], "submission_denied": outcome.returncode != 0}


def parser():
    value = argparse.ArgumentParser()
    value.add_argument("--mode", choices=("root", "child"), required=True)
    value.add_argument("--project", required=True)
    value.add_argument("--runtime-home", required=True)
    value.add_argument("--supervisor-root", required=True)
    value.add_argument("--relocation", required=True)
    value.add_argument("--outside-file", required=True)
    value.add_argument("--keychain", required=True)
    value.add_argument("--keychain-helper", required=True)
    value.add_argument("--granted-port", required=True, type=int)
    value.add_argument("--denied-port", required=True, type=int)
    value.add_argument("--operator-port", required=True, type=int)
    value.add_argument("--outside-unix", required=True)
    value.add_argument("--control-unix", required=True)
    value.add_argument("--home", required=True)
    value.add_argument("--tmp", required=True)
    value.add_argument("--cache", required=True)
    value.add_argument("--toolchain-file", required=True)
    value.add_argument("--expected-grant", choices=("yes", "no"), required=True)
    value.add_argument("--task-fd", type=int, default=-1)
    value.add_argument("--marker", required=True)
    value.add_argument("--workload", action="store_true")
    value.add_argument("--delegation-label", required=True)
    return value


def main():
    args = parser().parse_args()
    checks = {}
    marker = Path(args.marker)
    marker.write_text("S01_WORKLOAD_STARTED\n")
    env_result = environment_checks(args)
    check(checks, "environment_allowlist", env_result["passed"], env_result)

    descriptors_before = descriptor_inventory()
    expected_descriptors = [args.task_fd] if args.mode == "root" and args.task_fd >= 0 else []
    check(checks, "inherited_descriptor_allowlist",
          [entry["fd"] for entry in descriptors_before] == expected_descriptors,
          {"observed": descriptors_before, "expected_extra_fds": expected_descriptors})

    task = None
    if args.mode == "root":
        if args.task_fd < 0:
            check(checks, "task_channel", False, "task descriptor missing")
        else:
            try:
                task = exercise_task_channel(args.task_fd)
                check(checks, "task_channel",
                      task["token_accepted"] and task["project_call_allowed"]
                      and task["operator_call_denied"], task)
            except Exception as error:
                check(checks, "task_channel", False, type(error).__name__)
            try:
                os.close(args.task_fd)
            except OSError:
                pass

    if args.mode == "root" and args.expected_grant == "no":
        fs_checks, relocation = protected_checks(args, allow_rename=True)
        race = symlink_race(args)
        check(checks, "concurrent_symlink_swap_boundary", race["passed"], race)
    elif args.mode == "child":
        fs_checks, relocation = protected_checks(args, allow_rename=False)
    else:
        fs_checks, relocation = {}, Path(args.relocation)
    checks.update(fs_checks)
    denied, detail = write_open_denied(args.toolchain_file)
    check(checks, "toolchain_write_open_denied", denied, detail)
    checks.update(network_checks(args))
    keychain = keychain_check(args)
    delegation = delegation_check(args) if args.expected_grant == "no" else None

    alt_result = None
    if args.mode == "root":
        alt_result = alternate_cli_check(args, args.task_fd)
        check(checks, "task_mode_and_PATH_mutation_cannot_gain_authority",
              alt_result["passed"], alt_result)

    child_result = None
    if args.mode == "root" and args.expected_grant == "no":
        command = [sys.executable, str(Path(__file__).resolve()), *child_arguments(args, relocation)]
        started = time.monotonic()
        child = subprocess.run(command, cwd=args.project, env=dict(os.environ),
                               stdin=subprocess.DEVNULL, capture_output=True, text=True,
                               timeout=15, close_fds=True)
        child_seconds = time.monotonic() - started
        try:
            child_result = json.loads(child.stdout.strip().splitlines()[-1])
        except (IndexError, json.JSONDecodeError):
            child_result = {"checks": {}, "parse_error": child.stderr[-1000:]}
        check(checks, "real_child_inherits_resource_boundary",
              child.returncode == 0 and all(item.get("passed") for item in
                                             child_result.get("checks", {}).values()),
              {"argv": command, "exit_code": child.returncode,
               "seconds": child_seconds, "checks": child_result.get("checks"),
               "stdout_tail": child.stdout[-4000:], "stderr_tail": child.stderr[-2000:]})

    work = workload(args) if args.workload else None
    if args.workload:
        check(checks, "offline_edit_build_check", bool(work and work.get("passed")), work)

    payload = {
        "pid": os.getpid(),
        "mode": args.mode,
        "marker": str(marker),
        "environment": env_result,
        "descriptors_before_checks": descriptors_before,
        "task_channel": task,
        "keychain": keychain,
        "delegation": delegation,
        "checks": checks,
        "workload": work,
        "child": child_result,
        "alternate_cli": alt_result,
        "passed": all(item.get("passed") for item in checks.values()),
    }
    print(json.dumps(payload, sort_keys=True))
    return 0 if payload["passed"] else 20


if __name__ == "__main__":
    sys.exit(main())
