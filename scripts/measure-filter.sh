#!/usr/bin/env bash
# Usage: measure-filter.sh <label> <cargo-args...>
# Example: measure-filter.sh avatar-base test -p rushdino-server --test it -- avatar_anatomy
set -euo pipefail
LABEL=${1:?label}; shift
OUT_DIR=${OUT_DIR:-.measure-out}
mkdir -p "$OUT_DIR"
LOG="$OUT_DIR/${LABEL}.log"
JSON="$OUT_DIR/${LABEL}.json"
export RUSTC_WRAPPER="${RUSTC_WRAPPER:-}"
START=$(date +%s)
set +e
cargo "$@" >"$LOG" 2>&1
RC=$?
set -e
SECS=$(( $(date +%s) - START ))
PASS=$(grep -E '^test result:' "$LOG" | awk '{s+=$4} END{print s+0}')
FAIL=$(grep -E '^test result:' "$LOG" | awk '{s+=$6} END{print s+0}')
IGN=$(grep -E '^test result:' "$LOG" | awk '{s+=$8} END{print s+0}')
python3 - "$JSON" "$LABEL" "$SECS" "$RC" "$PASS" "$FAIL" "$IGN" <<'PY'
import json,sys
path,label,secs,rc,pas,fail,ign=sys.argv[1:]
json.dump({"label":label,"secs":int(secs),"rc":int(rc),"pass":int(pas),"fail":int(fail),"ignored":int(ign)}, open(path,"w"), indent=2)
print(json.dumps({"label":label,"secs":int(secs),"rc":int(rc),"pass":int(pas),"fail":int(fail),"ignored":int(ign)}))
PY
