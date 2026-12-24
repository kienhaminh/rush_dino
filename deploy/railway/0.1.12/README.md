# Railway 0.1.12 upgrade

The published Linux amd64 image `haminhkien98/dinobot:0.1.12` has digest
`sha256:ab6d302907929fcc5d3a0494bd784faf350fc326b6674f37e68b0dc38f29d502`.
This directory records the one-time upgrade used by that image. Subsequent
server builds use the normal [Railway deployment](../README.md).

The bridge accepts the completed 0.1.11 schema or the first-release baseline.
It runs before the server, with exclusive home and configuration locks, and
prepares a database copy. It retains the old database, credentials and bot
mapping under `service/before-release-20261216` inside the home. Directory
renames happen separately from the database swap. Back up the entire volume
before upgrading. To roll back, stop the service and restore the matching
home and database before switching images. An image rollback alone cannot
undo the UUID changes.

## Rebuild for testing

Run these commands from the repository root with Rust, Zig, cargo-zigbuild
and Docker available. The two source revisions keep the frozen migration
history out of the main workspace. The version override only affects the
temporary build. The result is a local image for testing.

```bash
set -euo pipefail
work=$(mktemp -d)
mkdir -p "$work/src/crates/common/examples/bridge" "$work/image"
git archive 3c4c5dcbaacd9a00121c1ffccce6a27ea6d05483 | tar -x -C "$work/src"
git archive 1c08a032536a88cbc298c908707115e1ee32b046 \
  crates/common/migrations crates/common/migrations_legacy \
  crates/common/migrations_legacy_2026_11 'crates/common/src/db*.rs' \
  crates/common/src/bot_files.rs | tar -x --strip-components=2 -C "$work/src/crates/common/examples/bridge"
cp deploy/railway/0.1.12/release_bridge.rs "$work/src/crates/common/examples/"
cat > "$work/image/Dockerfile" <<'DOCKERFILE'
FROM haminhkien98/dinobot:0.1.11
LABEL org.opencontainers.image.version="0.1.12" org.opencontainers.image.revision="" org.opencontainers.image.description="RushDino Server 0.1.12, first-release SQLite baseline, upgrade from 0.1.11"
COPY --chmod=0755 rushdino /usr/local/bin/rushdino
COPY --chmod=0755 release-bridge /usr/local/bin/release-bridge
COPY --chmod=0755 entrypoint.sh /usr/local/bin/entrypoint.sh
DOCKERFILE
cd "$work/src"
python3 - <<'PY'
from pathlib import Path
import re
p = Path("crates/common/examples/bridge/src/db.rs")
p.write_text(p.read_text().replace('sqlx::migrate!("./', 'sqlx::migrate!("./examples/bridge/'))
p = Path("Cargo.toml")
p.write_text(p.read_text().replace('version = "0.1.4"', 'version = "0.1.12"', 1))
p = Path("Cargo.lock")
p.write_text(re.sub(r'(name = "rushdino-[^"]+"\nversion = ")0.1.4"', r'\g<1>0.1.12"', p.read_text()))
entry = Path("deploy/railway/entrypoint.sh").read_text()
marker = 'if [ -n "${LITESTREAM_REPLICA_URL:-}" ]; then'
assert entry.count(marker) == 1
Path("../image/entrypoint.sh").write_text(entry.replace(marker, '''if [ -f "${RUSHDINO_HOME}/data.db" ]; then
  (umask 077; "${AS_SERVER_USER[@]}" /usr/local/bin/release-bridge)
fi

''' + marker))
PY
export CARGO_TARGET_DIR="$work/target" RUSTC_WRAPPER=""
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo zigbuild --locked --release --target x86_64-unknown-linux-gnu.2.36 -p rushdino-cli
cargo zigbuild --locked --release --target x86_64-unknown-linux-gnu.2.36 -p rushdino-common --example release_bridge
cp "$work/target/x86_64-unknown-linux-gnu/release/rushdino" ../image/
cp "$work/target/x86_64-unknown-linux-gnu/release/examples/release_bridge" ../image/release-bridge
docker buildx build --platform linux/amd64 --load --provenance=false -t dinobot:local-rebuild ../image
```
