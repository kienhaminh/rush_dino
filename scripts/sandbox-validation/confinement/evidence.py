"""Bounded subprocess and retained-evidence helpers for the S01 fixture."""

import hashlib
import os
import signal
import subprocess
import time
from pathlib import Path


def sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def rescue_group(pgid):
    outcome = {"pgid": pgid, "sigterm_sent": False, "sigkill_sent": False,
               "group_absent": False}
    try:
        os.killpg(pgid, signal.SIGTERM)
        outcome["sigterm_sent"] = True
    except ProcessLookupError:
        outcome["group_absent"] = True
        return outcome
    except OSError as error:
        outcome["error"] = f"SIGTERM: {error}"
    time.sleep(0.15)
    try:
        os.killpg(pgid, signal.SIGKILL)
        outcome["sigkill_sent"] = True
    except ProcessLookupError:
        outcome["group_absent"] = True
    except OSError as error:
        outcome["error"] = f"SIGKILL: {error}"
    return outcome


def run(command, *, timeout=10, env=None, cwd=None, logs=None):
    started = time.monotonic()
    process = None
    try:
        process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   text=True, env=env, cwd=cwd, stdin=subprocess.DEVNULL,
                                   close_fds=True, start_new_session=True)
        stdout, stderr = process.communicate(timeout=timeout)
        row = {"argv": [str(part) for part in command], "exit_code": process.returncode,
               "stdout": stdout[-8000:], "stderr": stderr[-8000:],
               "seconds": time.monotonic() - started}
    except subprocess.TimeoutExpired:
        cleanup = rescue_group(process.pid) if process is not None else {"status": "not-started"}
        try:
            stdout, stderr = process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            stdout = stderr = "process-group cleanup left inherited pipes open"
            for stream in (process.stdout, process.stderr):
                if stream is not None:
                    stream.close()
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                pass
        row = {"argv": [str(part) for part in command], "exit_code": process.returncode,
               "stdout": stdout[-8000:], "stderr": stderr[-8000:],
               "seconds": time.monotonic() - started, "timeout": timeout,
               "outer_process_group_cleanup": cleanup}
    except KeyboardInterrupt:
        cleanup = rescue_group(process.pid) if process is not None else {"status": "not-started"}
        if process is not None:
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                pass
            for stream in (process.stdout, process.stderr):
                if stream is not None:
                    stream.close()
        if logs is not None:
            logs.append({"argv": [str(part) for part in command],
                         "interrupted": True, "outer_process_group_cleanup": cleanup,
                         "seconds": time.monotonic() - started})
        raise
    except OSError as error:
        row = {"argv": [str(part) for part in command], "exit_code": None,
               "stdout": "", "stderr": f"{type(error).__name__}: {error}",
               "seconds": time.monotonic() - started}
    if logs is not None:
        logs.append(row)
    return row


def result(status, detail, evidence=None):
    value = {"status": status, "detail": detail}
    if evidence is not None:
        value["evidence"] = evidence
    return value


def observe_rescued_groups(rows, logs):
    rescues = [row for row in rows if "pgid" in row]
    rescues.extend(row["outer_process_group_cleanup"] for row in logs
                   if "pgid" in row.get("outer_process_group_cleanup", {}))
    observations = []
    for pgid in sorted({row["pgid"] for row in rescues}):
        deadline = time.monotonic() + 2
        observation = {"pgid": pgid, "group_absent": False}
        while True:
            try:
                os.killpg(pgid, 0)
            except ProcessLookupError:
                observation["group_absent"] = True
                break
            except OSError as error:
                observation["error"] = str(error)
                break
            if time.monotonic() >= deadline:
                break
            time.sleep(0.05)
        observations.append(observation)
    return observations


def digest_tree(root):
    rows = []
    for path in sorted(Path(root).rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS":
            rows.append({"path": str(path.relative_to(root)), "sha256": sha256(path),
                         "bytes": path.stat().st_size})
    return rows
