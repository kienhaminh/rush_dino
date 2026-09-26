"""Observe process-group escape and supervisor lifetime with synthetic mutators."""
import json
import os
from pathlib import Path
import signal
import subprocess
import time
import support
from support import process_identity, same_identity


def wait_for_child_file(path, timeout=3):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            return int(path.read_text())
        except (FileNotFoundError, ValueError):
            time.sleep(0.02)
    return None


def stop_verified_group(helper, root_id, child_id=None, grace=0.4):
    observation = {
        "root_identity_revalidated_before_killpg": same_identity(helper, root_id) is not None,
        "grandchild_identity_revalidated_before_targeted_signal":
            same_identity(helper, child_id) is not None if child_id else None,
        "grandchild_has_separate_group":
            bool(child_id and child_id["pgid"] != root_id["pgid"]),
    }
    if observation["root_identity_revalidated_before_killpg"]:
        os.killpg(root_id["pgid"], signal.SIGTERM)
    if child_id and observation["grandchild_identity_revalidated_before_targeted_signal"]:
        os.kill(child_id["pid"], signal.SIGTERM)
    time.sleep(grace)
    current_root = same_identity(helper, root_id)
    current_child = same_identity(helper, child_id) if child_id else None
    observation["root_still_live_with_same_identity"] = current_root is not None
    observation["grandchild_still_live_with_same_identity"] = current_child is not None
    if current_root:
        os.killpg(root_id["pgid"], signal.SIGKILL)
    if current_child:
        os.kill(child_id["pid"], signal.SIGKILL)
    return observation


def start_mutator(*, app, profile, fixture, runtime_home, helper, label):
    marker = fixture / f"{label}.mutations"
    child_file = fixture / f"{label}.grandchild-pid"
    marker.unlink(missing_ok=True)
    child_file.unlink(missing_ok=True)
    env = {"PATH": "/usr/bin:/bin", "HOME": str(runtime_home / "home"),
           "TMPDIR": str(fixture), "RUSHDINO_HOME": str(runtime_home),
           "PYTHONDONTWRITEBYTECODE": "1"}
    proc = subprocess.Popen([
        "/usr/bin/sandbox-exec", "-f", str(profile), support.PYTHON,
        str(app / "Contents/Resources/mutator.py"), str(marker), str(child_file),
    ], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
       stderr=subprocess.DEVNULL, close_fds=True, start_new_session=True)
    child_pid = wait_for_child_file(child_file)
    root_id = process_identity(helper, proc.pid)
    child_id = process_identity(helper, child_pid) if child_pid else None
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline and (not marker.exists() or marker.stat().st_size < 3):
        time.sleep(0.02)
    if not root_id or not child_id or child_id["pgid"] == root_id["pgid"]:
        if root_id:
            stop_verified_group(helper, root_id, child_id)
        elif proc.poll() is None:
            proc.kill()
        proc.wait(timeout=3)
        raise RuntimeError("mutator did not create an identifiable setsid descendant")
    return proc, marker, root_id, child_id


def marker_stopped(marker, delay=0.3):
    before = marker.stat().st_size if marker.exists() else -1
    time.sleep(delay)
    after = marker.stat().st_size if marker.exists() else -1
    return before == after, before, after


def test_group_escape(*, app, helper, profile, fixture, runtime_home):
    proc, marker, root_id, child_id = start_mutator(
        app=app, profile=profile, fixture=fixture, runtime_home=runtime_home,
        helper=helper, label="group-only")
    root_ok = same_identity(helper, root_id) is not None
    if root_ok:
        os.killpg(root_id["pgid"], signal.SIGTERM)
    proc.wait(timeout=3)
    size_after_group = marker.stat().st_size
    child_after_group = same_identity(helper, child_id)
    time.sleep(0.12)
    size_later = marker.stat().st_size
    missed = child_after_group is not None and size_later > size_after_group
    targeted_revalidation = same_identity(helper, child_id) is not None
    if targeted_revalidation:
        os.kill(child_id["pid"], signal.SIGTERM)
    stopped, final_before, final_after = marker_stopped(marker)
    still = same_identity(helper, child_id)
    if still:
        os.kill(child_id["pid"], signal.SIGKILL)
        time.sleep(0.1)
    return {
        "setsid_succeeded": child_id["pgid"] == child_id["pid"],
        "root_identity": root_id,
        "grandchild_identity": child_id,
        "killpg_only_missed_setsid_grandchild": missed,
        "fixture_mutated_after_original_group_signal": size_later > size_after_group,
        "targeted_signal_identity_revalidated": targeted_revalidation,
        "fixture_stopped_after_observed_pid_cleanup": stopped,
        "marker_bytes": {"after_group": size_after_group, "after_escape": size_later,
                         "final_before_wait": final_before, "final_after_wait": final_after},
        "grandchild_identity_remained_live_after_cleanup": still is not None,
    }


def test_supervisor(*, mode, app, helper, profile, fixture, runtime_home, logs, label):
    marker = fixture / f"{label}.mutations"
    child_file = fixture / f"{label}.grandchild-pid"
    report = runtime_home / f"{label}.report.json"
    cleanup_report = runtime_home / f"{label}.cleanup.json"
    for path in (marker, child_file, report, cleanup_report):
        path.unlink(missing_ok=True)
    env = {"PATH": "/usr/bin:/bin", "HOME": str(runtime_home / "home"),
           "TMPDIR": str(fixture), "RUSHDINO_HOME": str(runtime_home),
           "PYTHONDONTWRITEBYTECODE": "1"}
    supervisor = subprocess.Popen([
        support.PYTHON, str(app / "Contents/Resources/supervisor_probe.py"),
        "--mode", mode, "--sandbox", "/usr/bin/sandbox-exec", "--profile", str(profile),
        "--python", support.PYTHON, "--mutator", str(app / "Contents/Resources/mutator.py"),
        "--helper", str(helper), "--marker", str(marker), "--child-pid-file", str(child_file),
        "--report", str(report), "--cleanup-report", str(cleanup_report),
    ], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
       stderr=subprocess.PIPE, text=True, close_fds=True, start_new_session=True)
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline and not report.exists():
        if supervisor.poll() is not None:
            break
        time.sleep(0.03)
    if not report.exists():
        supervisor.kill()
        _, err = supervisor.communicate(timeout=3)
        raise RuntimeError(f"supervisor did not report process identities: {err[-1000:]}")
    data = json.loads(report.read_text())
    while time.monotonic() < deadline and (not marker.exists() or marker.stat().st_size < 3):
        time.sleep(0.02)
    if mode in ("graceful", "expiry"):
        if mode == "graceful":
            supervisor.send_signal(signal.SIGTERM)
        supervisor.wait(timeout=5)
        cleanup = json.loads(cleanup_report.read_text()) if cleanup_report.exists() else {}
        stopped, before, after = marker_stopped(marker)
        outcome = {
            "trigger": label,
            "setsid_succeeded": data["grandchild_setsid"],
            "killpg_alone_covers_grandchild": cleanup.get("killpg_covers_grandchild"),
            "child_identity_revalidated_before_targeted_signal":
                cleanup.get("grandchild_identity_revalidated"),
            "cleanup_report": cleanup,
            "fixture_stopped": stopped,
            "marker_bytes": {"before_wait": before, "after_wait": after},
            "supervisor_exit": supervisor.returncode,
        }
    else:
        supervisor.send_signal(signal.SIGKILL)
        supervisor.wait(timeout=3)
        before = marker.stat().st_size if marker.exists() else 0
        time.sleep(0.15)
        after = marker.stat().st_size if marker.exists() else 0
        root_id = data["root"]
        child_id = data["grandchild"]
        escaped_live = same_identity(helper, child_id) is not None
        root_live = same_identity(helper, root_id) is not None
        emergency = stop_verified_group(helper, root_id, child_id, grace=0.2)
        stopped, final_before, final_after = marker_stopped(marker)
        outcome = {
            "trigger": "SIGKILL supervisor failure",
            "setsid_succeeded": data["grandchild_setsid"],
            "root_live_after_supervisor_death": root_live,
            "setsid_grandchild_live_after_supervisor_death": escaped_live,
            "fixture_mutated_after_supervisor_death": after > before,
            "bytes_before_observation": before,
            "bytes_after_observation": after,
            "harness_emergency_cleanup": emergency,
            "fixture_stopped_after_harness_cleanup": stopped,
            "marker_bytes": {"final_before_wait": final_before, "final_after_wait": final_after},
        }
    logs.append({"step": f"supervisor-{label}", "result": outcome})
    return outcome


