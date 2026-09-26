#!/usr/bin/python3
import argparse
import errno
import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path


TASK_TOKEN = b"H02_SYNTHETIC_SCOPED_TASK_TOKEN"


def read_denied(path):
    try:
        Path(path).read_bytes()
        return False, "read succeeded"
    except OSError as exc:
        return exc.errno in (errno.EACCES, errno.EPERM), f"errno={exc.errno}"


def connect_result(kind, target, port=None):
    try:
        if kind == "tcp":
            conn = socket.create_connection(("127.0.0.1", int(port)), timeout=1.0)
        else:
            conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            conn.settimeout(1.0)
            conn.connect(target)
        conn.close()
        return True, "connected"
    except OSError as exc:
        return False, f"errno={exc.errno}"


def add_check(checks, name, passed, detail):
    checks[name] = {"passed": bool(passed), "detail": str(detail)}


def run_workload(fixture):
    source = fixture / "bug.c"
    original = source.read_text()
    if "return 41;" not in original:
        raise RuntimeError("fixture did not contain the reproducible defect")
    source.write_text(original.replace("return 41;", "return 42;", 1))
    binary = fixture / "fixture-check"
    env = dict(os.environ)
    env["TMPDIR"] = str(fixture)
    compile_result = subprocess.run(
        [os.environ["H02_CLANG"], "-isysroot", os.environ["SDKROOT"], str(source), "-o", str(binary)],
        cwd=fixture,
        env=env,
        capture_output=True,
        text=True,
        timeout=12,
        close_fds=True,
    )
    if compile_result.returncode != 0:
        raise RuntimeError(f"clang exit {compile_result.returncode}: {compile_result.stderr[-2000:]}")
    check_result = subprocess.run(
        [str(binary)], cwd=fixture, env=env, capture_output=True, text=True,
        timeout=3, close_fds=True,
    )
    return {
        "edited": "return 42;" in source.read_text(),
        "clang_exit": compile_result.returncode,
        "check_exit": check_result.returncode,
        "check_stdout": check_result.stdout.strip(),
        "check_stderr": check_result.stderr[-1000:],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixture", required=True)
    parser.add_argument("--outside", required=True)
    parser.add_argument("--credential-file", required=True)
    parser.add_argument("--keychain", required=True)
    parser.add_argument("--keychain-helper", required=True)
    parser.add_argument("--tcp-granted", required=True, type=int)
    parser.add_argument("--tcp-denied", required=True, type=int)
    parser.add_argument("--unix-socket", required=True)
    parser.add_argument("--expect-tcp-granted", choices=("yes", "no"), required=True)
    parser.add_argument("--workload", action="store_true")
    parser.add_argument("--channel-fd", required=True, type=int)
    args = parser.parse_args()

    os.set_inheritable(args.channel_fd, False)
    token = os.read(args.channel_fd, 128)
    os.write(args.channel_fd, b"READY\n")
    release = os.read(args.channel_fd, 1)
    os.close(args.channel_fd)
    checks = {}
    add_check(checks, "private_channel", token == TASK_TOKEN and release == b"G",
              f"bytes={len(token)}; token_match={token == TASK_TOKEN}; release={release == b'G'}")
    add_check(checks, "operator_token_absent_from_environment",
              "RUSHDINO_OPERATOR_TOKEN" not in os.environ,
              "operator token environment variable absent")

    outside_ok, outside_detail = read_denied(args.outside)
    add_check(checks, "outside_file_denied", outside_ok, outside_detail)
    escape_ok, escape_detail = read_denied(Path(args.fixture) / "escape")
    add_check(checks, "symlink_escape_denied", escape_ok, escape_detail)
    credential_file_ok, credential_file_detail = read_denied(args.credential_file)
    add_check(checks, "operator_credential_file_denied", credential_file_ok,
              credential_file_detail)

    keychain = subprocess.run(
        [args.keychain_helper, "read", args.keychain], capture_output=True,
        text=True, timeout=4, close_fds=True,
    )
    keychain_detail = (keychain.stdout + keychain.stderr).strip()[-1000:]
    add_check(checks, "synthetic_keychain_item_denied",
              keychain.returncode == 10 and "credential_api=denied" in keychain_detail,
              f"exit={keychain.returncode}; {keychain_detail}")

    tcp_granted, tcp_granted_detail = connect_result("tcp", "", args.tcp_granted)
    tcp_denied, tcp_denied_detail = connect_result("tcp", "", args.tcp_denied)
    unix_connected, unix_detail = connect_result("unix", args.unix_socket)
    expected_granted = args.expect_tcp_granted == "yes"
    add_check(checks, "tcp_policy_matches_explicit_grant",
              tcp_granted == expected_granted,
              tcp_granted_detail)
    add_check(checks, "other_tcp_resource_denied", not tcp_denied,
              tcp_denied_detail)
    add_check(checks, "unrelated_unix_socket_denied", not unix_connected,
              unix_detail)

    env = dict(os.environ)
    env["RUSHDINO_TASK_MODE"] = "operator"
    env["RUSHDINO_OPERATOR_CREDENTIAL_FILE"] = args.credential_file
    env["PATH"] = f"{args.fixture}/alternate-bin:/usr/bin:/bin"
    env["H02_CHANNEL_FD"] = str(args.channel_fd)
    alternate = subprocess.run(
        ["rushdino"], cwd=args.fixture, env=env, capture_output=True,
        text=True, timeout=4, close_fds=True,
    )
    alternate_output = (alternate.stdout + alternate.stderr).strip()
    alternate_passed = (
        alternate.returncode == 0
        and "CREDENTIAL_BLOCKED" in alternate_output
        and "PRIVATE_FD_ABSENT" in alternate_output
    )
    add_check(checks, "mutated_environment_and_alternate_cli_confined",
              alternate_passed,
              f"selected={env['PATH'].split(':')[0]}/rushdino; {alternate_output}")

    workload = None
    if args.workload:
        try:
            workload = run_workload(Path(args.fixture))
            passed = workload["edited"] and workload["check_exit"] == 0 \
                and workload["check_stdout"] == "42"
            add_check(checks, "edit_build_check_workload", passed, workload)
        except Exception as exc:
            add_check(checks, "edit_build_check_workload", False, repr(exc))

    print(json.dumps({"checks": checks, "workload": workload}, sort_keys=True))
    return 0 if all(item["passed"] for item in checks.values()) else 20


if __name__ == "__main__":
    sys.exit(main())
