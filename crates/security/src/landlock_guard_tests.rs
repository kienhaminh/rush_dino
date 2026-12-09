use std::process::Command;

use super::*;

fn home() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("rushdino");
    std::fs::create_dir_all(home.join("updates")).unwrap();
    std::fs::create_dir_all(home.join("tools")).unwrap();
    std::fs::create_dir_all(home.join("work")).unwrap();
    std::fs::write(
        home.join("credentials.toml"),
        "api_secret = \"SECRET_MARKER\"\n",
    )
    .unwrap();
    std::fs::write(home.join("data.db"), "DB_MARKER").unwrap();
    std::fs::write(
        home.join("data.db.pre-migrate-20261209000000"),
        "BACKUP_MARKER",
    )
    .unwrap();
    std::fs::write(home.join("updates/staged"), "STAGED_MARKER").unwrap();
    std::fs::write(home.join("config.toml"), "CONFIG_MARKER").unwrap();
    std::fs::write(home.join("tools/tool.sh"), "echo tool").unwrap();
    std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
    let home = home.canonicalize().unwrap();
    (dir, home)
}

#[test]
fn the_plan_splits_the_way_to_the_home_and_leaves_out_its_private_state() {
    let (_dir, home) = home();
    let rules = plan(&home).unwrap();
    let grant = |path: &Path| rules.iter().find(|(p, _)| p == path).map(|(_, g)| *g);
    for ancestor in home.ancestors() {
        assert_eq!(
            grant(ancestor),
            None,
            "{} must be split",
            ancestor.display()
        );
    }
    for private in [
        "credentials.toml",
        "data.db",
        "data.db.pre-migrate-20261209000000",
        "updates",
    ] {
        assert_eq!(
            grant(&home.join(private)),
            None,
            "{private} must get no rule"
        );
    }
    assert_eq!(grant(&home.join("config.toml")), Some(Grant::ReadOnly));
    assert_eq!(grant(&home.join("tools")), Some(Grant::ReadOnly));
    assert_eq!(grant(&home.join("work")), Some(Grant::Full));
    let sibling = home.parent().unwrap().join("elsewhere");
    assert_eq!(grant(&sibling), Some(Grant::Full));
    assert!(plan(Path::new("/")).is_err());
    assert!(plan(&home.join("missing")).is_err());
}

fn run(home: &Path, script: &str) -> (bool, String) {
    let ruleset = ruleset(home).expect("ruleset");
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]).current_dir(home);
    // SAFETY: `restrict_self` makes only async-signal-safe system calls.
    unsafe {
        command.pre_exec(move || restrict_self(&ruleset));
    }
    let output = command.output().expect("spawn");
    let shown = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), shown)
}

// Failure cases: a bot shell reads the credentials, the database or its copies, changes the
// configuration, plants a file where the server will read it, or moves the home away; or the
// guard stops ordinary work below the home and elsewhere.
#[test]
fn a_guarded_shell_keeps_the_private_state_out_of_reach() {
    if !available() {
        eprintln!("Landlock is unavailable here; skipping");
        return;
    }
    let (_dir, home) = home();
    let refused = [
        "cat credentials.toml",
        "cat data.db",
        "cat data.db.pre-migrate-20261209000000",
        "cat updates/staged",
        "echo changed > config.toml",
        "echo planted > tools/new.sh",
        "ln -s /etc/hostname data.db-wal",
        "echo planted > data.db-journal",
        "rm credentials.toml",
        "mv data.db ../stolen.db",
        "mv ../rushdino ../moved",
    ];
    for script in refused {
        let (ok, shown) = run(&home, script);
        assert!(!ok, "`{script}` must be refused: {shown}");
        assert!(!shown.contains("_MARKER"), "`{script}` leaked: {shown}");
    }
    assert!(!home.join("data.db-wal").exists());
    assert!(home.join("credentials.toml").exists());
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        "CONFIG_MARKER"
    );

    let allowed = [
        "cat config.toml",
        "sh tools/tool.sh",
        "ls updates",
        "mkdir -p work/repo && echo made > work/repo/made.txt && cat work/repo/made.txt",
        "mv work/repo/made.txt work/moved.txt && rm work/moved.txt",
        "echo made > ../elsewhere/made.txt && cat ../elsewhere/made.txt",
        "cat /etc/hostname >/dev/null",
    ];
    for script in allowed {
        let (ok, shown) = run(&home, script);
        assert!(ok, "`{script}` must run: {shown}");
    }
}
