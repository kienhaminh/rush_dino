#!/usr/bin/python3
import argparse
import json
import os
import signal
import subprocess
import time
from pathlib import Path


def identity(helper, pid):
    result = subprocess.run([helper, "identity", str(pid)], capture_output=True,
                           text=True, timeout=2, close_fds=True)
    if result.returncode != 0:
        return None
    return json.loads(result.stdout)


def same_process(helper, expected):
    current = identity(helper, expected["pid"])
    return current is not None and current.get("status") != 5 and all(
        current[key] == expected[key]
        for key in ("pid", "pgid", "start_sec", "start_usec")
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("graceful", "expiry", "crash"), required=True)
    parser.add_argument("--sandbox", required=True)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--python", required=True)
    parser.add_argument("--mutator", required=True)
    parser.add_argument("--helper", required=True)
    parser.add_argument("--marker", required=True)
    parser.add_argument("--child-pid-file", required=True)
    parser.add_argument("--report", required=True)
    parser.add_argument("--cleanup-report", required=True)
    args = parser.parse_args()

    child_pid_file = Path(args.child_pid_file)
    child_pid_file.unlink(missing_ok=True)
    env = {"PATH": "/usr/bin:/bin", "TMPDIR": str(Path(args.marker).parent),
           "RUSHDINO_HOME": str(Path(args.marker).parent / "runtime")}
    process = subprocess.Popen(
        [args.sandbox, "-f", args.profile, args.python, args.mutator,
         args.marker, args.child_pid_file],
        env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, close_fds=True, start_new_session=True,
    )

    deadline = time.monotonic() + 3
    child_pid = None
    while time.monotonic() < deadline:
        try:
            child_pid = int(child_pid_file.read_text())
            break
        except (FileNotFoundError, ValueError):
            if process.poll() is not None:
                break
            time.sleep(0.02)
    root_identity = identity(args.helper, process.pid)
    child_identity = identity(args.helper, child_pid) if child_pid else None
    if not root_identity or not child_identity or root_identity["pgid"] != process.pid \
            or child_identity["pgid"] == root_identity["pgid"]:
        process.kill()
        process.wait(timeout=2)
        raise RuntimeError("could not establish separate session/process-group identities")

    record = {
        "supervisor_pid": os.getpid(),
        "root": root_identity,
        "grandchild": child_identity,
        "grandchild_setsid": child_identity["pgid"] == child_identity["pid"],
        "ownership_basis": "proc_pidinfo pid, process group, and start timeval",
    }

    def stop_group(_signum, _frame):
        report = {
            "signal": "SIGTERM",
            "root_identity_revalidated": same_process(args.helper, root_identity),
            "grandchild_identity_revalidated": same_process(args.helper, child_identity),
            "killpg_covers_grandchild": child_identity["pgid"] == root_identity["pgid"],
        }
        if report["root_identity_revalidated"]:
            os.killpg(root_identity["pgid"], signal.SIGTERM)
        if report["grandchild_identity_revalidated"]:
            os.kill(child_identity["pid"], signal.SIGTERM)
        try:
            process.wait(timeout=0.4)
        except subprocess.TimeoutExpired:
            pass
        time.sleep(0.1)
        current_root = identity(args.helper, root_identity["pid"])
        current_child = identity(args.helper, child_identity["pid"])
        still_owned = any(
            current is not None
            and current.get("status") != 5
            and current["pgid"] == expected["pgid"]
            and current["start_sec"] == expected["start_sec"]
            and current["start_usec"] == expected["start_usec"]
            for current, expected in ((current_root, root_identity),
                                      (current_child, child_identity))
        )
        report["live_member_identity_revalidated_before_sigkill"] = still_owned
        if same_process(args.helper, root_identity):
            os.killpg(root_identity["pgid"], signal.SIGKILL)
        if same_process(args.helper, child_identity):
            os.kill(child_identity["pid"], signal.SIGKILL)
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            report["root_reap_timed_out"] = True
        report["supervised_child_exit"] = process.poll()
        Path(args.cleanup_report).write_text(json.dumps(report, sort_keys=True) + "\n")
        os._exit(0)

    if args.mode in ("graceful", "expiry"):
        signal.signal(signal.SIGTERM, stop_group)
    Path(args.report).write_text(json.dumps(record, sort_keys=True) + "\n")
    if args.mode == "expiry":
        time.sleep(.5)
        stop_group(None, None)
    while True:
        time.sleep(1)


if __name__ == "__main__":
    main()
