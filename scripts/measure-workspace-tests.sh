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
export MEASURE_OUTDIR="$OUTDIR"
export MEASURE_LABEL="$LABEL"
export MEASURE_SKIP_TEST="$SKIP_TEST"
export MEASURE_BINLIST="$BINLIST"
export MEASURE_SUMMARY="$SUMMARY"
export MEASURE_COMPILE_SECS="$COMPILE_SECS"
export MEASURE_COMPILE_RC="$CRC"
python3 - <<'PY'
import json, os, re, shutil, subprocess, sys, time
from pathlib import Path
outdir=Path(os.environ["MEASURE_OUTDIR"])
label=os.environ["MEASURE_LABEL"]
skip=os.environ["MEASURE_SKIP_TEST"]
binlist=Path(os.environ["MEASURE_BINLIST"])
summary_path=Path(os.environ["MEASURE_SUMMARY"])
compile_secs=int(os.environ["MEASURE_COMPILE_SECS"])
compile_rc=int(os.environ["MEASURE_COMPILE_RC"])
pkgs={}
bins=[]
out_dirs={}

def write_summary(bins, runs, run_secs, stage, error):
  summary={
    "label": label,
    "skip": skip,
    "stage": stage,
    "error": error,
    "compile_secs": compile_secs,
    "compile_rc": compile_rc,
    "bin_count": len(bins),
    "run_count": len(runs),
    "sequential_run_secs": round(run_secs,3),
    "bins": sorted(runs, key=lambda x: -x["secs"]),
  }
  summary_path.write_text(json.dumps(summary, indent=2))
  print(f"SUMMARY stage={stage} compile={summary['compile_secs']}s sequential_run={summary['sequential_run_secs']}s bin_count={len(bins)}")
  if error:
    print(f"ERROR {stage}: {error}")
  print("TOP_BINS:")
  for b in summary["bins"][:12]:
    print(f"  {b['secs']:8.2f}s  {b['target']}  pass={b['pass']} fail={b['fail']}")

def fail(stage, error, bins=None, runs=None, run_secs=0):
  bins=[] if bins is None else bins
  runs=[] if runs is None else runs
  binlist.write_text("\n".join(b.get("exe","") for b in bins)+"\n")
  Path(outdir/f"{label}-bins.json").write_text(json.dumps(bins, indent=2))
  write_summary(bins, runs, run_secs, stage, error)
  sys.exit(1)

def cargo_test_env(pkg_id):
  if not pkg_id or pkg_id not in pkgs:
    raise RuntimeError(f"compiler-artifact package_id {pkg_id!r} not found in cargo metadata packages")
  pkg=pkgs[pkg_id]
  if not pkg.get("manifest_path"):
    raise RuntimeError(f"package {pkg_id!r} is missing manifest_path in cargo metadata")
  manifest=Path(pkg["manifest_path"]).resolve()
  ver=pkg.get("version","")
  vmain,_,vpre=ver.partition("+")[0].partition("-")
  vp=(vmain.split(".")+["0","0","0"])[:3]
  base_env={
    k: v
    for k, v in os.environ.items()
    if k not in ("CARGO_MANIFEST_DIR", "CARGO_MANIFEST_PATH", "OUT_DIR")
    and not k.startswith("CARGO_PKG_")
  }
  env={
    **base_env,
    "CARGO": os.environ.get("CARGO") or shutil.which("cargo") or "cargo",
    "CARGO_MANIFEST_DIR": str(manifest.parent),
    "CARGO_MANIFEST_PATH": str(manifest),
    "CARGO_PKG_NAME": pkg.get("name",""),
    "CARGO_PKG_VERSION": ver,
    "CARGO_PKG_VERSION_MAJOR": vp[0],
    "CARGO_PKG_VERSION_MINOR": vp[1],
    "CARGO_PKG_VERSION_PATCH": vp[2],
    "CARGO_PKG_VERSION_PRE": vpre,
    "CARGO_PKG_AUTHORS": ":".join(pkg.get("authors") or []),
    "CARGO_PKG_DESCRIPTION": pkg.get("description") or "",
    "CARGO_PKG_HOMEPAGE": pkg.get("homepage") or "",
    "CARGO_PKG_REPOSITORY": pkg.get("repository") or "",
    "CARGO_PKG_LICENSE": pkg.get("license") or "",
    "CARGO_PKG_LICENSE_FILE": pkg.get("license_file") or "",
    "CARGO_PKG_README": pkg.get("readme") or "",
    "CARGO_PKG_RUST_VERSION": pkg.get("rust_version") or "",
  }
  if pkg_id in out_dirs:
    env["OUT_DIR"]=out_dirs[pkg_id]
  return env, manifest.parent

# Compile failure is already known; do not require metadata to report it.
if compile_rc != 0:
  print("BINS=0")
  fail("compile", f"cargo test --workspace --no-run exited {compile_rc}", bins)

try:
  meta_raw=subprocess.check_output(
    ["cargo","metadata","--no-deps","--format-version","1"],
    text=True,
  )
except subprocess.CalledProcessError as exc:
  fail("metadata", f"cargo metadata exited {exc.returncode}")
try:
  meta=json.loads(meta_raw)
except json.JSONDecodeError as exc:
  fail("metadata", f"cargo metadata JSON is malformed: {exc}")
packages=meta.get("packages") if isinstance(meta, dict) else None
if not isinstance(packages, list):
  fail("metadata", "cargo metadata is missing a packages list")
for item in packages:
  if not isinstance(item, dict) or not item.get("id"):
    fail("metadata", "cargo metadata package entry is invalid")
  pkgs[item["id"]]=item

# Prefer cargo json message for executables
p=subprocess.run(
  ["cargo","test","--workspace","--no-run","--message-format=json"],
  capture_output=True, text=True
)
seen=set()
for line in p.stdout.splitlines():
  try: o=json.loads(line)
  except Exception: continue
  if o.get("reason")=="build-script-executed" and o.get("package_id") and o.get("out_dir"):
    out_dirs[o["package_id"]]=o["out_dir"]
    continue
  if o.get("reason")!="compiler-artifact": continue
  if not o.get("profile",{}).get("test"): continue
  exe=o.get("executable")
  if not exe: continue
  pkg_id=o.get("package_id","")
  name=o.get("target",{}).get("name") or "unknown"
  key=(exe,name)
  if key in seen: continue
  seen.add(key)
  bins.append({"exe":exe,"target":name,"package_id":pkg_id})
binlist.write_text("\n".join(b["exe"] for b in bins)+"\n")
Path(outdir/f"{label}-bins.json").write_text(json.dumps(bins, indent=2))
print(f"BINS={len(bins)}")
if p.returncode != 0:
  fail("discovery", f"cargo test --no-run --message-format=json exited {p.returncode}", bins)
if not bins:
  fail("discovery", "no runnable test binaries discovered", bins)

# Validate every artifact before launching any test binary.
try:
  for b in bins:
    cargo_test_env(b.get("package_id",""))
except RuntimeError as exc:
  fail("validation", str(exc), bins)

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
  run_env,run_cwd=cargo_test_env(b.get("package_id",""))
  t0=time.time()
  with open(log,"w") as log_f:
    r=subprocess.run([exe,"--skip",skip], env=run_env, cwd=str(run_cwd), stdout=log_f, stderr=subprocess.STDOUT)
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
if any(item["rc"] != 0 or item["fail"] > 0 for item in runs):
  fail("test", "one or more test binaries failed", bins, runs, total_run)
write_summary(bins, runs, total_run, "ok", "")
PY
echo "DONE_MEASURE_${LABEL}"
