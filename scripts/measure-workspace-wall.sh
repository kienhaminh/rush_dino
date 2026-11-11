#!/usr/bin/env bash
# Full workspace wall time (compile+run as cargo does it), warm-cache friendly.
set -euo pipefail
LABEL=${1:?label}
OUTDIR=${2:-.measure-out}
SKIP_TEST=${SKIP_TEST:-delegation_at_the_max_depth_inside_an_inbox_turn_fits_a_worker_stack}
export RUSTC_WRAPPER="${RUSTC_WRAPPER:-}"
mkdir -p "$OUTDIR"
LOG="$OUTDIR/${LABEL}-wall.log"
START=$(date +%s)
set +e
cargo test --workspace --no-fail-fast -- --skip "$SKIP_TEST" >"$LOG" 2>&1
RC=$?
set -e
END=$(date +%s)
SECS=$((END-START))
python3 - <<PY
import re, json
from pathlib import Path
out=Path("$LOG").read_text(errors="replace")
pass_n=fail_n=ign=0
for m in re.finditer(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", out):
  pass_n += int(m.group(1)); fail_n += int(m.group(2)); ign += int(m.group(3))
fails=re.findall(r"^test (\S+) \.\.\. FAILED$", out, re.M)
slow=re.findall(r"test (\S+) has been running for over (\d+) seconds", out)
summary={"label":"$LABEL","secs":$SECS,"rc":$RC,"pass":pass_n,"fail":fail_n,"ignored":ign,"failed_names":fails,"slow_warnings":slow,"skip":"$SKIP_TEST"}
Path("$OUTDIR/${LABEL}-wall.json").write_text(json.dumps(summary, indent=2))
print(json.dumps(summary, indent=2))
PY
echo DONE_WALL_$LABEL
exit "$RC"
