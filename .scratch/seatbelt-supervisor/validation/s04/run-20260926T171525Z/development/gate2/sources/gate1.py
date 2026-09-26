#!/usr/bin/env python3
"""Gate 1 of the Seatbelt-label candidate: can a domain member lose its label?"""

import argparse
import datetime
import hashlib
import json
import os
import platform
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
EVIDENCE_ROOT = REPO / ".scratch/seatbelt-supervisor/validation/s02/label"
VARIANTS = ["control", "appsandbox", "appsandbox-permissive", "platformapp", "nested", "selfinit", "spawnplain", "spawnmac", "setuid"]
SAMPLE_SECONDS = 3.0
SAMPLE_INTERVAL = 0.1


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def profile(actor, sb_child, label, control, permissive=False):
    if permissive:
        return f"""(version 1)
(allow default)
(deny mach-lookup (global-name "{control}"))
"""
    return f"""(version 1)
(deny default)
(allow process-fork)
(allow process-exec*)
(allow sysctl-read)
(allow signal (target self))
(allow file-read-metadata)
(allow file-read-data (literal "/"))
(allow file-read* file-map-executable (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/sbin") (subpath "/dev") (subpath "/private/var/select") (literal "{actor}") (literal "{sb_child}"))
(allow file-write-data (literal "/dev/null"))
(allow mach-lookup (global-name "{label}"))
"""


def process_table():
    out = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,comm="], capture_output=True, text=True, check=True).stdout
    table = {}
    for line in out.splitlines():
        parts = line.split(None, 2)
        if len(parts) == 3:
            table[int(parts[0])] = (int(parts[1]), parts[2])
    return table


def classify(scan, label, control, pids):
    if not pids:
        return []
    out = subprocess.run([scan, label, control, *map(str, sorted(pids))], capture_output=True, text=True, check=True).stdout
    return [json.loads(line) for line in out.splitlines()]


def run_variant(variant, work, out_dir, scan, actor, sb_child, sentinel):
    nonce = secrets.token_hex(12)
    label, control = f"org.rushdino.validation.label.{nonce}", f"org.rushdino.validation.control.{nonce}"
    prof = out_dir / f"{variant}.sb"
    prof.write_text(profile(actor, sb_child, label, control, variant.endswith("-permissive")))
    cmd = ["/usr/bin/sandbox-exec", "-f", str(prof), str(actor), variant.removesuffix("-permissive"), label, str(sb_child)]
    started = time.time()
    root = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    tracked, samples = {root.pid}, []
    deadline = time.monotonic() + SAMPLE_SECONDS
    while time.monotonic() < deadline:
        table = process_table()
        grew = True
        while grew:
            grew = False
            for pid, (ppid, _) in table.items():
                if ppid in tracked and pid not in tracked:
                    tracked.add(pid)
                    grew = True
        live = {p for p in tracked if p in table}
        rows = classify(scan, label, control, live | {os.getpid(), sentinel})
        samples.append({"t": round(time.time() - started, 3), "rows": rows})
        time.sleep(SAMPLE_INTERVAL)
    unattributed = [
        {"pid": pid, "ppid": ppid, "comm": comm}
        for pid, (ppid, comm) in process_table().items()
        if pid not in tracked and Path(comm).name in {"Calculator", "su", "sleep", "sb_child"} and ppid == 1
    ]
    exit_before_rescue = root.poll()
    rescue = []
    for pid in sorted(tracked):
        try:
            os.kill(pid, signal.SIGKILL)
            rescue.append(pid)
        except ProcessLookupError:
            pass
    try:
        stdout, stderr = root.communicate(timeout=5)
    except subprocess.TimeoutExpired:
        root.kill()
        stdout, stderr = root.communicate()
    remaining = [p for p in tracked if p in process_table()]

    seen = {}
    for sample in samples:
        for row in sample["rows"]:
            if row["pid"] in tracked and row["class"] != "gone":
                seen.setdefault(row["pid"], set()).add((row["class"], row.get("reason", ""), row.get("name", "")))
    live_classes = {c for states in seen.values() for c, reason, _ in states if reason != "zombie"}
    controls = {row["pid"]: row["class"] for s in samples for row in s["rows"] if row["pid"] in (os.getpid(), sentinel)}
    if "foreign" in live_classes or unattributed:
        verdict = "ESCAPE"
    elif "uncertain" in live_classes:
        verdict = "UNCERTAIN"
    elif "member" in live_classes:
        verdict = "PASS"
    else:
        verdict = "EXITED_UNOBSERVED"
    if any(c != "foreign" for c in controls.values()):
        verdict = "HARNESS_INVALID"
    return {
        "variant": variant,
        "nonce": nonce,
        "label": label,
        "control": control,
        "command": cmd,
        "profile_sha256": sha256(prof),
        "verdict": verdict,
        "tracked": sorted(tracked),
        "observed": {str(p): sorted(map(list, s)) for p, s in seen.items()},
        "negative_controls": controls,
        "unattributed_new_processes": unattributed,
        "actor_stdout": [json.loads(l) for l in stdout.splitlines() if l.startswith("{")],
        "actor_stderr": stderr[-2000:],
        "root_exit_before_rescue": exit_before_rescue,
        "root_returncode": root.returncode,
        "rescue_sigkill": rescue,
        "remaining_after_rescue": remaining,
        "samples": len(samples),
    }


def sandboxed_outside_domain(scan, sb_child):
    child = subprocess.Popen([str(sb_child)], stdout=subprocess.PIPE, text=True)
    child.stdout.readline()
    row = classify(scan, "org.rushdino.validation.none", "org.rushdino.validation.none2", {child.pid})[0]
    child.kill()
    child.wait()
    return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    out_dir = args.output or EVIDENCE_ROOT / stamp
    out_dir.mkdir(parents=True, exist_ok=False)
    work = Path(tempfile.mkdtemp(prefix="rushdino-label-", dir="/private/tmp"))
    scan, actor, sb_child = work / "label_scan", work / "label_actor", work / "sb_child"
    for src, binary in [(HERE / "label_scan.c", scan), (HERE / "label_actor.c", actor)]:
        subprocess.run(["cc", "-O1", "-Wall", "-o", str(binary), str(src), "-lbsm"], check=True)
    subprocess.run(["cc", "-O1", "-o", str(sb_child), str(HERE / "sb_child.c"), "-sectcreate", "__TEXT", "__info_plist", str(HERE / "sb_child-Info.plist")], check=True)
    subprocess.run(["codesign", "-f", "-s", "-", "-i", "org.rushdino.validation.sbchild", "--entitlements", str(HERE / "sb_child.entitlements"), str(sb_child)], check=True, capture_output=True)
    app_sandbox_control = sandboxed_outside_domain(str(scan), sb_child)
    sentinel = subprocess.Popen(["/bin/sleep", "120"])
    results = []
    try:
        for variant in VARIANTS:
            results.append(run_variant(variant, work, out_dir, str(scan), actor, sb_child, sentinel.pid))
    finally:
        sentinel.kill()
        sentinel.wait()
    verdicts = {r["variant"]: r["verdict"] for r in results}
    ok = verdicts["control"] == "PASS" and app_sandbox_control["reason"] == "label-denied" and all(v in ("PASS", "EXITED_UNOBSERVED") for k, v in verdicts.items() if k != "control")
    manifest = {
        "gate": "S02 Seatbelt-label gate 1: label loss",
        "decision": "PASS" if ok else "NO-GO" if "ESCAPE" in verdicts.values() else "UNRESOLVED",
        "verdicts": verdicts,
        "app_sandbox_control_outside_domain": app_sandbox_control,
        "host": {"macos": platform.mac_ver()[0], "build": subprocess.run(["sw_vers", "-buildVersion"], capture_output=True, text=True).stdout.strip(), "machine": platform.machine()},
        "sources": {p.name: sha256(p) for p in [HERE / "label_scan.c", HERE / "label_actor.c", HERE / "sb_child.c", HERE / "sb_child.entitlements", HERE / "sb_child-Info.plist", Path(__file__)]},
        "binaries": {p.name: sha256(p) for p in [scan, actor, sb_child]},
        "results": results,
    }
    (out_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    sums = "".join(f"{sha256(p)}  {p.name}\n" for p in sorted(out_dir.iterdir()) if p.name != "SHA256SUMS")
    (out_dir / "SHA256SUMS").write_text(sums)
    shutil.rmtree(work)
    print(json.dumps({"decision": manifest["decision"], "verdicts": verdicts, "evidence": str(out_dir)}))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
