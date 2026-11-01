//! Fake local CLIs (Codex, Antigravity) for tests.
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const WARMUP: &str = "RUSHDINO_FAKE_CLI_WARMUP";

/// Installs `source` as the executable `dir/name`. A child `cp` writes it, so no
/// test holds it open for writing (Linux ETXTBSY), and it has already run once,
/// so macOS's slow first exec cannot hit a caller's timeout. `source` starts
/// with a `sh` or `python3` shebang; its second line must not need to be first.
pub fn install(dir: &Path, name: &str, source: &str) -> PathBuf {
    let (shebang, body) = source.split_once('\n').expect("fake CLI shebang");
    let skip = if shebang.contains("python") {
        format!("import os, sys\nif os.environ.get('{WARMUP}'): sys.exit(0)")
    } else {
        format!("[ -n \"${WARMUP}\" ] && exit 0")
    };
    let script = dir.join(format!("{name}.src"));
    let binary = dir.join(name);
    std::fs::write(&script, format!("{shebang}\n{skip}\n{body}")).expect("write fake CLI");
    let status = Command::new("cp")
        .arg(&script)
        .arg(&binary)
        .status()
        .expect("copy fake CLI");
    assert!(status.success(), "copy fake CLI: {status}");
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
        .expect("make fake CLI executable");
    let status = Command::new(&binary)
        .env(WARMUP, "1")
        .stdin(Stdio::null())
        .status()
        .expect("warm up fake CLI");
    assert!(status.success(), "warm up fake CLI: {status}");
    binary
}
