#!/usr/bin/env bash
# Watch macos/Sources for changes and automatically rebuild & reload RushDino.app fast.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "👀 Watching macos/Sources for changes..."
echo "🚀 Running initial build..."
./scripts/build-and-run.sh

python3 - << 'EOF'
import os
import subprocess
import time

watch_dir = "macos/Sources"

def get_mtimes():
    mtimes = {}
    for root, _, files in os.walk(watch_dir):
        for f in files:
            if f.endswith(".swift"):
                p = os.path.join(root, f)
                try:
                    mtimes[p] = os.path.getmtime(p)
                except OSError:
                    pass
    return mtimes

last_mtimes = get_mtimes()
print("👀 Watching for changes... (Press Ctrl+C to stop)")

while True:
    try:
        time.sleep(0.5)
    except KeyboardInterrupt:
        break

    current_mtimes = get_mtimes()
    changed_file = None
    for p, mt in current_mtimes.items():
        if p not in last_mtimes or mt > last_mtimes[p]:
            changed_file = p
            break
    if not changed_file and len(current_mtimes) != len(last_mtimes):
        changed_file = "Files changed"

    if changed_file:
        last_mtimes = current_mtimes
        print(f"\n⚡ Detected change in: {changed_file}")
        print("🔄 Rebuilding & reloading (fast mode)...")
        subprocess.run(["./scripts/build-and-run.sh", "fast"])
        print("👀 Watching for changes... (Press Ctrl+C to stop)")
EOF
