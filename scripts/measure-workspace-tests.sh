#!/usr/bin/env bash
# Measure cargo workspace test compile vs run wall times.
# Usage: measure-workspace-tests.sh <label> [outdir]
# Env: SKIP_TEST (default: delegation_at_the_max_depth_inside_an_inbox_turn_fits_a_worker_stack)
#      RUSTC_WRAPPER (cleared to "" by default in this script)
set -euo pipefail
LABEL=${1:?label}
OUTDIR=${2:-.measure-out}
SKIP_TEST=${SKIP_TEST:-delegation_at_the_max_depth_inside_an_inbox_turn_fits_a_worker_stack}
export RUSTC_WRAPPER="${RUSTC_WRAPPER:-}"
mkdir -p "$OUTDIR"
SUMMARY="$OUTDIR/${LABEL}-summary.json"
BINLIST="$OUTDIR/${LABEL}-bins.txt"
COMPILE_LOG="$OUTDIR/${LABEL}-compile.log"
RUN_LOG="$OUTDIR/${LABEL}-run.log"

echo "label=$LABEL skip=$SKIP_TEST" | tee "$OUTDIR/${LABEL}-meta.txt"

# --- compile (no-run) ---
START=$(date +%s)
set +e
cargo test --workspace --no-run >"$COMPILE_LOG" 2>&1
CRC=$?
set -e
END=$(date +%s)
COMPILE_SECS=$((END-START))
echo "COMPILE rc=$CRC secs=$COMPILE_SECS"

# Discover test executables from the compile log / target
python3 - <<PY
import json, os, re, subprocess, time
from pathlib import Path
outdir=Path("$OUTDIR")
label="$LABEL"
skip="$SKIP_TEST"
# Prefer cargo json message for executables
p=subprocess.run(
  ["cargo","test","--workspace","--no-run","--message-format=json"],
  capture_output=True, text=True
)
bins=[]
seen=set()
for line in p.stdout.splitlines():
  try: o=json.loads(line)
  except Exception: continue
  if o.get("reason")!="compiler-artifact": continue
  if not o.get("profile",{}).get("test"): continue
  exe=o.get("executable")
  if not exe: continue
  pkg=o.get("package_id","?").split(" ")[0].split("/")[-1] if "/" in o.get("package_id","") else o.get("package_id","?")
  # package_id like path+rushdino-agent@0.1.3
  pkg_id=o.get("package_id","")
  m=re.search(r'rushdino-[a-z0-9-]+|path\+file://.*/([^@#]+)', pkg_id)
  name=o.get("target",{}).get("name") or "unknown"
  key=(exe,name)
  if key in seen: continue
  seen.add(key)
  bins.append({"exe":exe,"target":name,"package_id":pkg_id})
Path("$BINLIST").write_text("\n".join(b["exe"] for b in bins)+"\n")
Path(outdir/f"{label}-bins.json").write_text(json.dumps(bins, indent=2))
print(f"BINS={len(bins)}")

# --- run each binary ---
runs=[]
total_start=time.time()
for b in bins:
  exe=b["exe"]
  tname=b["target"]
  safe=tname.replace("/","_")
  pkg_short=re.search(r"rushdino-[a-z0-9-]+", b.get("package_id",""))
  pkg_bit=(pkg_short.group(0) if pkg_short else "pkg")
  log=outdir/f"{label}-bin-{pkg_bit}-{safe}-{Path(exe).name}.log"
  t0=time.time()
  r=subprocess.run([exe,"--skip",skip], stdout=open(log,"w"), stderr=subprocess.STDOUT)
  dt=time.time()-t0
  text=log.read_text(errors="replace")
  # parse last test result line
  pass_n=fail_n=ign=0
  for m in re.finditer(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", text):
    pass_n=int(m.group(1)); fail_n=int(m.group(2)); ign=int(m.group(3))
  # top slow tests from "has been running for over N seconds" or ignore
  slow=re.findall(r"test (\S+) has been running for over (\d+) seconds", text)
  runs.append({
    "target": tname, "exe": exe, "secs": round(dt,3), "rc": r.returncode,
    "pass": pass_n, "fail": fail_n, "ignored": ign,
    "slow_warnings": [{"test":a,"over_secs":int(b)} for a,b in slow],
  })
  print(f"RUN {tname}: secs={dt:.2f} rc={r.returncode} pass={pass_n} fail={fail_n}")
total_run=time.time()-total_start
# Wall of sequential bin runs (not parallelized)
summary={
  "label": label,
  "skip": skip,
  "compile_secs": $COMPILE_SECS,
  "compile_rc": $CRC,
  "bin_count": len(bins),
  "sequential_run_secs": round(total_run,3),
  "bins": sorted(runs, key=lambda x: -x["secs"]),
}
Path("$SUMMARY").write_text(json.dumps(summary, indent=2))
print(f"SUMMARY compile={summary['compile_secs']}s sequential_run={summary['sequential_run_secs']}s")
# Print top 10 slowest binaries
print("TOP_BINS:")
for b in summary["bins"][:12]:
  print(f"  {b['secs']:8.2f}s  {b['target']}  pass={b['pass']} fail={b['fail']}")
PY
echo DONE_MEASURE_$LABEL
