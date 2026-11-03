use std::path::{Path, PathBuf};

use super::*;

fn grant(root: &Path) -> ServiceGrant {
    ServiceGrant {
        writable: vec![root.join("project/.rushdino/worktrees/abc")],
        protected: vec![root.join("home")],
        network: Network::HttpsAndLoopback,
        domain: "0123456789abcdef0123456789abcdef".into(),
    }
}

#[cfg(target_os = "macos")]
fn run(profile: &str, script: &str) -> std::process::Output {
    sandbox_command(profile, Path::new("/bin/sh"))
        .arg("-c")
        .arg(script)
        .output()
        .expect("sandbox-exec")
}

// Seatbelt policy literals use Unix absolute paths; Windows has no Seatbelt backend.
#[cfg(unix)]
#[test]
fn service_profile_denies_its_control_name_after_the_writes() {
    let root = PathBuf::from("/private/tmp/rushdino-service");
    let policy = compile_service(&grant(&root)).expect("compiles");
    let profile = &policy.profile;
    assert!(profile.contains("(allow default)"));
    assert!(profile.contains(
        "(deny mach-lookup (global-name \"org.rushdino.control.0123456789abcdef0123456789abcdef\"))"
    ));
    let writes = profile.find("(allow file-write* (subpath").unwrap();
    let protected = profile.find("(deny file-read* file-write*").unwrap();
    assert!(writes < protected, "protected state is denied last");
    assert!(profile.contains("(allow network-bind (local tcp \"localhost:*\"))"));
    assert!(profile.contains("(deny network*)"));
}

#[test]
fn service_grants_refuse_writes_inside_protected_state_and_bad_domains() {
    let root = PathBuf::from("/private/tmp/rushdino-service");
    let mut inside = grant(&root);
    inside.writable.push(root.join("home/cache"));
    assert!(compile_service(&inside).unwrap_err().contains("protected"));
    let mut domain = grant(&root);
    domain.domain = "env:1".into();
    assert!(compile_service(&domain).is_err());
    let mut empty = grant(&root);
    empty.writable.clear();
    assert!(compile_service(&empty).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn service_profile_confines_writes_and_closes_protected_state() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let grant = grant(&root);
    let worktree = &grant.writable[0];
    std::fs::create_dir_all(worktree).unwrap();
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::write(root.join("home/secret"), "s").unwrap();
    std::fs::write(root.join("project/readme"), "r").unwrap();
    let profile = compile_service(&grant).unwrap().profile;

    let ok = run(
        &profile,
        &format!(
            "echo hi > '{}/out' && cat '{}/project/readme'",
            worktree.display(),
            root.display()
        ),
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ok.stdout), "r");
    assert!(worktree.join("out").exists(), "the worktree is writable");

    let outside = run(
        &profile,
        &format!("echo x > '{}/project/x'", root.display()),
    );
    assert!(!outside.status.success(), "writes outside are denied");
    let secret = run(&profile, &format!("cat '{}/home/secret'", root.display()));
    assert!(!secret.status.success(), "protected state is unreadable");
}
