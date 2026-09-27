#!/bin/sh
# usage: loop.sh <iterations> <logfile>
BIN=$(ls -t target/debug/deps/artifacts-* | grep -v '\.d$' | head -1)
N=$1; LOG=$2; pass=0; fail=0
: > "$LOG"
echo "binary: $BIN  git: $(git rev-parse --short HEAD)$(git diff --quiet || echo +dirty)" >> "$LOG"
for i in $(seq 1 "$N"); do
  if out=$("$BIN" --test-threads=1 2>&1); then pass=$((pass+1)); echo "run $i: pass" >> "$LOG"
  else fail=$((fail+1)); echo "run $i: FAIL" >> "$LOG"; echo "$out" | grep -E "panicked|Error|reset|Reset" | head -5 >> "$LOG"; fi
done
echo "total=$N pass=$pass fail=$fail" >> "$LOG"
