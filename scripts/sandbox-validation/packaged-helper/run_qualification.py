#!/usr/bin/env python3
"""Run the S04 qualification: package per signing mode, identity + measurements, S02/S03 replays, S01 through the
packaged helper, S01 host rerun."""

import argparse
import datetime
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
SUITES = HERE.parent
REPO = HERE.parents[2]
EVIDENCE = REPO / ".scratch/seatbelt-supervisor/validation/s04"


def run(argv, env=None, log=None):
    with open(log, "w") as stream:
        proc = subprocess.run(list(map(str, argv)), env=env, stdout=stream, stderr=subprocess.STDOUT, cwd=REPO)
    lines = []
    for line in Path(log).read_text().splitlines():
        try:
            lines.append(json.loads(line))
        except ValueError:
            continue
    return {"argv": list(map(str, argv)), "returncode": proc.returncode, "last": lines[-1] if lines else None}


def wait_quiet(limit=4.0, timeout=600):
    started = time.monotonic()
    while True:
        load = subprocess.run(["/usr/sbin/sysctl", "-n", "vm.loadavg"], capture_output=True, text=True).stdout.strip()
        if float(load.strip("{} ").split()[0]) < limit or time.monotonic() - started > timeout:
            return {"loadavg": load, "waited_s": round(time.monotonic() - started, 1)}
        time.sleep(5)


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("adhoc", "development"), nargs="+", default=["adhoc", "development"])
    parser.add_argument("--skip-s01", action="store_true")
    args = parser.parse_args()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    out = EVIDENCE / f"run-{stamp}"
    out.mkdir(parents=True)
    summary = {"gate": "S04 packaged Supervisor qualification", "modes": {}, "distribution": "adhoc",
               "commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=REPO, text=True).strip(),
               "dirty": bool(subprocess.check_output(["git", "status", "--porcelain", "--", "scripts"], cwd=REPO,
                                                     text=True).strip())}
    for mode in args.mode:
        target = out / mode
        target.mkdir()
        package_dir = Path(f"/private/tmp/rushdino-s04-package-{mode}")
        if package_dir.exists():
            shutil.rmtree(package_dir)
        steps = {"package": run([sys.executable, HERE / "build_bundle.py", "--mode", mode, "--out", package_dir],
                                log=target / "package.log")}
        manifest = package_dir / "package.json"
        shutil.copy2(manifest, target / "package.json")
        package = json.loads(manifest.read_text())
        steps["quiet_wait"] = wait_quiet()
        steps["s04"] = run([sys.executable, HERE / "run_identity_and_perf.py", "--package", manifest, "--output", target / "s04"],
                           log=target / "s04.log")
        env = {**os.environ, "S03_PACKAGE_MANIFEST": str(manifest)}
        steps["s03_replay"] = run([sys.executable, SUITES / "lifetime" / "run_fault_suite.py", "--output", target / "s03"],
                                  env=env, log=target / "s03.log")
        env = {**os.environ, "LABEL_PREBUILT_SCAN": package["scan"]["path"],
               "LABEL_PREBUILT_ACTOR": package["actor"]["path"]}
        steps["s02_gate2_replay"] = run([sys.executable, SUITES / "membership" / "run_control_races.py", "--output",
                                         target / "gate2"], env=env, log=target / "gate2.log")
        steps["s01_packaged"] = run([sys.executable, REPO / "scripts/sandbox-validation/confinement/run_confinement.py",
                                     "--package", manifest, "--evidence-root", target / "s01-packaged"],
                                    log=target / "s01-packaged.log")
        summary["modes"][mode] = steps
        (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    if not args.skip_s01:
        summary["s01_host_rerun"] = run([sys.executable, REPO / "scripts/sandbox-validation/confinement/run_confinement.py",
                                         "--evidence-root", out / "s01"], log=out / "s01.log")
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    (out / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.relative_to(out)}\n" for p in sorted(out.rglob("*"))
                                            if p.is_file() and p.name != "SHA256SUMS"))
    print(json.dumps({"evidence": str(out)}))


if __name__ == "__main__":
    sys.exit(main())
