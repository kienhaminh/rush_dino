#!/usr/bin/env python3
"""Interrupt the real S01 fixture and verify conservative cleanup reporting."""

import argparse
import json
import os
import shlex
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

from s01_evidence import digest_tree
from s01_fixture import EVIDENCE_ROOT, ROOT, SCRIPT_DIR


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--phase", choices=("workload", "startup"), default="workload")
    args = parser.parse_args()
    evidence_root = EVIDENCE_ROOT / "interruption"
    evidence_root.mkdir(exist_ok=True)
    before_evidence = set(evidence_root.iterdir())
    before_roots = set(Path("/private/tmp").glob("rushdino-s01-*"))
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    argv = [sys.executable, str(SCRIPT_DIR / "s01_probe.py"),
            "--evidence-root", str(evidence_root)]
    marker = None
    control = tempfile.TemporaryDirectory(prefix="rushdino-s01-control-")
    control_root = Path(control.name)
    startup_marker = control_root / "git-started"
    wrapper = "#!/bin/sh\nset -eu\n/usr/bin/touch " + shlex.quote(str(startup_marker)) + \
        '\n/bin/sleep 30\nexec /usr/bin/git "$@"\n'
    env = dict(os.environ)
    if args.phase == "startup":
        (control_root / "git").write_text(wrapper)
        (control_root / "git").chmod(0o755)
        env["PATH"] = str(control_root) + ":" + env.get("PATH", "/usr/bin:/bin")
    with (evidence_root / (stamp + ".log")).open("w") as output:
        process = subprocess.Popen(argv, cwd=ROOT, env=env, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 30
            while process.poll() is None and time.monotonic() < deadline:
                if args.phase == "startup" and startup_marker.is_file():
                    marker = startup_marker
                    break
                for root in (set(Path("/private/tmp").glob("rushdino-s01-*")) - before_roots
                             if args.phase == "workload" else []):
                    candidate = root / "project/.s01/default-deny-workload.started"
                    if candidate.is_file():
                        marker = candidate
                        break
                if marker is not None:
                    break
                time.sleep(0.005)
        finally:
            if process.poll() is None:
                process.terminate()
            try:
                process.wait(timeout=60)
            finally:
                control.cleanup()
    runs = [path for path in set(evidence_root.iterdir()) - before_evidence if path.is_dir()]
    if len(runs) != 1:
        raise RuntimeError("interrupted probe did not retain exactly one evidence directory")
    evidence = runs[0]
    manifest = json.loads((evidence / "manifest.json").read_text())
    observations = manifest.get("process_rescue_observations", [])
    resources_clean = (manifest.get("fixture_temp_root_removed") is True
                       and manifest.get("keychain_cleanup_exit") == 0) if args.phase == "workload" else (
                           "fixture_temp_root_removed" not in manifest
                           and "keychain_cleanup_exit" not in manifest)
    passed = marker is not None and process.returncode == 1 \
        and manifest["result"] == "HARNESS_LIMITED" \
        and manifest["outer_harness_cleanup"]["status"] == "unconfirmed" \
        and not manifest["outer_harness_cleanup"]["errors"] \
        and observations and all(row["group_absent"] for row in observations) \
        and resources_clean
    result = {"result": "PASS" if passed else "FAIL", "argv": argv, "phase": args.phase,
              "scope": "interruption reporting only; not lifetime qualification",
              "signal": "SIGTERM", "signal_after_marker": str(marker) if marker else None,
              "probe_exit": process.returncode, "probe_result": manifest["result"],
              "cleanup": manifest["outer_harness_cleanup"], "groups": observations}
    if args.phase == "startup":
        (evidence / "startup-git.sh").write_text(wrapper)
    (evidence / "interruption-check.json").write_text(json.dumps(result, indent=2) + "\n")
    (evidence / "SHA256SUMS").write_text(
        "".join(f"{row['sha256']}  {row['path']}\n" for row in digest_tree(evidence)))
    print(json.dumps({"evidence": str(evidence), **result}, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
