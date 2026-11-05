//! Failure modes (negative first): a fenced command reads the runtime's credentials or database by
//! name, glob, another program or a symlink; it writes outside its roots or into a closed file; a
//! folder that holds closed files (Main's workspace is the runtime home) opens them by being
//! writable; everyday work breaks: writing in the workspace or a temp root, reading the rest.
use std::path::{Path, PathBuf};

use super::{available, command};
use crate::seatbelt::Fence;

struct Setup {
    _root: tempfile::TempDir,
    home: PathBuf,
    workspace: PathBuf,
    outside: PathBuf,
}

/// A runtime home with closed state, a workspace beside it, and a folder outside both. The root is
/// under the target directory, not a temp root, as a real runtime home is.
fn setup() -> Setup {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
    std::fs::create_dir_all(&base).unwrap();
    let root = tempfile::tempdir_in(&base).unwrap();
    let path = root.path().canonicalize().unwrap();
    let home = path.join("home");
    let workspace = path.join("workspace");
    let outside = path.join("outside");
    for dir in [
        &home,
        &workspace,
        &outside,
        &home.join(".supervisor"),
        &home.join("skills"),
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(
        home.join("credentials.toml"),
        "api_secret = \"landlock-secret\"\n",
    )
    .unwrap();
    std::fs::write(home.join("data.db"), "landlock-db").unwrap();
    std::fs::write(home.join(".supervisor/state"), "landlock-state").unwrap();
    std::fs::write(home.join("config.toml"), "port = 1\n").unwrap();
    std::fs::write(outside.join("readme.txt"), "outside-readable").unwrap();
    Setup {
        _root: root,
        home,
        workspace,
        outside,
    }
}

fn closed(home: &Path) -> Vec<PathBuf> {
    [
        "config.toml",
        "config.tmp",
        "credentials.toml",
        "data.db",
        "data.db-wal",
        "data.db-shm",
        ".supervisor",
    ]
    .iter()
    .map(|name| home.join(name))
    .collect()
}

/// Runs `script` under `fence` in `cwd`; returns whether it succeeded and its output.
fn sh(fence: &Fence, cwd: &Path, script: &str) -> (bool, String) {
    let output = command(Path::new("/bin/sh"), fence)
        .args(["-c", script])
        .current_dir(cwd)
        .output()
        .expect("fenced shell starts");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

fn workspace_fence(s: &Setup) -> Fence {
    Fence {
        writable: vec![s.workspace.clone()],
        protected: closed(&s.home),
    }
}

#[test]
fn a_fenced_command_cannot_read_the_runtime_state_by_any_name() {
    if !available() {
        return;
    }
    let s = setup();
    let fence = workspace_fence(&s);
    let home = s.home.display();
    for script in [
        format!("cat {home}/credentials.toml"),
        format!("cat {home}/cred*"),
        format!("cat {home}/data.db"),
        format!("cat {home}/.supervisor/state"),
        format!("find {home} -name 'cred*' -exec cat {{}} +"),
        format!("python3 -c \"print(open('{home}/credentials.toml').read())\""),
        format!("cd {home} && cat ./credentials.toml"),
        format!(
            "cp {home}/credentials.toml {}/stolen",
            s.workspace.display()
        ),
    ] {
        let (_, output) = sh(&fence, &s.workspace, &script);
        assert!(!output.contains("landlock-secret"), "{script}: {output}");
        assert!(!output.contains("landlock-db"), "{script}: {output}");
        assert!(!output.contains("landlock-state"), "{script}: {output}");
    }
    assert!(!s.workspace.join("stolen").exists());
}

#[test]
fn a_symlink_to_a_closed_file_stays_closed() {
    if !available() {
        return;
    }
    let s = setup();
    std::os::unix::fs::symlink(s.home.join("credentials.toml"), s.outside.join("link")).unwrap();
    let fence = workspace_fence(&s);
    let (ok, output) = sh(
        &fence,
        &s.workspace,
        &format!("cat {}/link", s.outside.display()),
    );
    assert!(!ok && !output.contains("landlock-secret"), "{output}");
}

#[test]
fn a_fenced_command_writes_only_in_its_roots() {
    if !available() {
        return;
    }
    let s = setup();
    let fence = workspace_fence(&s);
    for (script, target) in [
        ("echo x > made.txt", None),
        (
            &*format!("echo x > {}/escaped.txt", s.outside.display()),
            Some(s.outside.join("escaped.txt")),
        ),
        (
            &*format!("echo x > {}/credentials.toml", s.home.display()),
            None,
        ),
        (
            &*format!("truncate -s 0 {}/data.db", s.home.display()),
            None,
        ),
        (&*format!("rm -f {}/data.db", s.home.display()), None),
        (
            &*format!(
                "mv {}/readme.txt {}/",
                s.outside.display(),
                s.workspace.display()
            ),
            None,
        ),
    ] {
        let (ok, output) = sh(&fence, &s.workspace, script);
        if script == "echo x > made.txt" {
            assert!(ok, "{script}: {output}");
            continue;
        }
        assert!(!ok, "{script} ran: {output}");
        if let Some(target) = target {
            assert!(!target.exists(), "{script}");
        }
    }
    assert_eq!(
        std::fs::read_to_string(s.home.join("data.db")).unwrap(),
        "landlock-db"
    );
    assert!(std::fs::read_to_string(s.home.join("credentials.toml"))
        .unwrap()
        .contains("landlock-secret"));
    assert!(s.outside.join("readme.txt").exists());
    assert!(s.workspace.join("made.txt").exists());
}

#[test]
fn a_workspace_holding_the_runtime_state_keeps_it_closed() {
    if !available() {
        return;
    }
    let s = setup();
    // Main outside a Project works in the runtime home itself.
    let fence = Fence {
        writable: vec![s.home.clone()],
        protected: closed(&s.home),
    };
    let (ok, output) = sh(&fence, &s.home, "cat credentials.toml; cat data.db");
    assert!(!ok, "{output}");
    assert!(!output.contains("landlock-secret") && !output.contains("landlock-db"));
    let (ok, _) = sh(&fence, &s.home, "echo x > credentials.toml");
    assert!(!ok);
    let (ok, _) = sh(&fence, &s.home, "rm -rf .supervisor");
    assert!(!ok);
    // A missing closed file cannot be planted either.
    let (ok, _) = sh(&fence, &s.home, "echo frames > data.db-wal");
    assert!(!ok);
    assert!(!s.home.join("data.db-wal").exists());
    assert!(s.home.join(".supervisor/state").exists());
    // Its other entries stay readable and writable.
    let (ok, output) = sh(
        &fence,
        &s.home,
        "echo note > skills/note.md && cat skills/note.md && ls",
    );
    assert!(ok, "{output}");
    assert!(output.contains("note"));
    assert!(
        output.contains("credentials.toml"),
        "listing stays open: {output}"
    );
}

#[test]
fn runtime_config_cannot_be_changed_through_shell_or_symlink() {
    if !available() {
        return;
    }
    let s = setup();
    std::os::unix::fs::symlink(s.home.join("config.toml"), s.home.join("alias")).unwrap();
    let fence = Fence::for_workspace(&s.home, &s.home, &[]);
    for script in [
        "echo x > config.toml",
        "echo x > alias",
        "echo x > config.tmp",
        "rm config.toml",
    ] {
        let (ok, output) = sh(&fence, &s.home, script);
        assert!(!ok, "{script}: {output}");
    }
    assert_eq!(
        std::fs::read_to_string(s.home.join("config.toml")).unwrap(),
        "port = 1\n"
    );
    assert!(!s.home.join("config.tmp").exists());
}

#[test]
fn everyday_work_runs_inside_the_fence() {
    if !available() {
        return;
    }
    let s = setup();
    let fence = Fence::for_workspace(&s.workspace, &s.home, &[]);
    let (ok, output) = sh(
        &fence,
        &s.workspace,
        &format!(
            "mktemp -d >/dev/null && t=$(mktemp) && echo tmp > \"$t\" && cat \"$t\" && rm \"$t\" \
             && echo ws > a && mkdir sub && mv a sub/b && cat sub/b \
             && cat {}/readme.txt && cat /etc/passwd >/dev/null && ls / >/dev/null \
             && echo quiet > /dev/null && python3 -c 'print(6*7)'",
            s.outside.display()
        ),
    );
    assert!(ok, "{output}");
    for expected in ["tmp", "ws", "outside-readable", "42"] {
        assert!(output.contains(expected), "{expected}: {output}");
    }
}

#[test]
fn an_unbuildable_fence_denies_the_command() {
    let fence = Fence {
        writable: Vec::new(),
        protected: Vec::new(),
    };
    // The probe fence builds; the denial path is the same pre-exec step without a ruleset.
    assert_eq!(
        super::restrict(None).unwrap_err().raw_os_error(),
        Some(libc::EPERM)
    );
    if available() {
        let (ok, _) = sh(&fence, Path::new("/"), "true");
        assert!(ok);
    }
}
