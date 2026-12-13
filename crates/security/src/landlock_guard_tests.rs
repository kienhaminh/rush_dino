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
    let rules = plan(&home, None, &Fence::open()).unwrap();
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
    assert!(plan(Path::new("/"), None, &Fence::open()).is_err());
    assert!(plan(&home.join("missing"), None, &Fence::open()).is_err());
}

fn run(home: &Path, script: &str) -> (bool, String) {
    run_with(home, None, script)
}

fn run_with(home: &Path, user_home: Option<&Path>, script: &str) -> (bool, String) {
    let ruleset = ruleset(home, user_home, &Fence::open()).expect("ruleset");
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

/// An operator home with credential stores, and a runtime home inside it.
fn operator_home() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().canonicalize().unwrap();
    let write = |path: &str, text: &str| {
        let path = user.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(".codex/auth.json", "CODEX_MARKER");
    write(".claude/.credentials.json", "CLAUDE_MARKER");
    write(".gemini/oauth_creds.json", "GEMINI_MARKER");
    write(".local/share/opencode/auth.json", "OPENCODE_MARKER");
    write(".aws/credentials", "AWS_MARKER");
    write(".gnupg/private-keys-v1.d/key", "GPG_MARKER");
    write(".config/chromium/Default/Cookies", "COOKIE_MARKER");
    write(".config/git/config", "[user]\nname = kim\n");
    write(
        ".docker/config.json",
        r#"{"auths":{"ghcr.io":{"auth":"DOCKER_MARKER"}}}"#,
    );
    write(".ssh/id_ed25519", "SSH_MARKER");
    write(".config/gh/hosts.yml", "oauth_token: GH_MARKER");
    write(".git-credentials", "https://kim:GIT_MARKER@github.com");
    write(".gitconfig", "[user]\nname = kim\n");
    write("notes.txt", "notes");
    std::fs::create_dir(user.join("scratch")).unwrap();
    let home = user.join(".rushdino");
    std::fs::create_dir_all(home.join("work")).unwrap();
    (dir, user, home)
}

#[test]
fn the_plan_leaves_out_the_operators_credential_stores() {
    let (_dir, user, home) = operator_home();
    let rules = plan(&home, Some(&user), &Fence::open()).unwrap();
    let grant = |path: &Path| rules.iter().find(|(p, _)| p == path).map(|(_, g)| *g);
    for closed in [
        ".codex/auth.json",
        ".claude/.credentials.json",
        ".gemini/oauth_creds.json",
        ".local/share/opencode/auth.json",
        ".aws",
        ".gnupg",
        ".config/chromium",
        ".docker/config.json",
        ".ssh",
        ".config/gh",
        ".git-credentials",
    ] {
        assert_eq!(grant(&user.join(closed)), None, "{closed} must get no rule");
    }
    for split in [".config", ".docker"] {
        assert_eq!(grant(&user.join(split)), None, "{split} must be split");
    }
    assert_eq!(grant(&user.join(".config/git")), Some(Grant::Full));
    assert_eq!(grant(&user.join(".gitconfig")), Some(Grant::Full));
    assert_eq!(grant(&user.join("notes.txt")), Some(Grant::Full));
    // Docker's settings stay open while a credential helper keeps the passwords.
    std::fs::write(
        user.join(".docker/config.json"),
        r#"{"auths":{"ghcr.io":{}},"credsStore":"desktop"}"#,
    )
    .unwrap();
    let rules = plan(&home, Some(&user), &Fence::open()).unwrap();
    assert!(rules
        .iter()
        .any(|(path, grant)| path == &user.join(".docker") && *grant == Grant::Full));
}

// Failure cases: a bot shell reads cloud keys, signing keys, a browser profile or Docker's
// stored registry login; or the guard stops it reading the rest of the operator's home.
#[test]
fn a_guarded_shell_cannot_open_the_operators_credential_stores() {
    if !available() {
        eprintln!("Landlock is unavailable here; skipping");
        return;
    }
    let (_dir, user, home) = operator_home();
    for script in [
        "cat ../.codex/auth.json",
        "cat ../.claude/.credentials.json",
        "cat ../.gemini/oauth_creds.json",
        "cat ../.local/share/opencode/auth.json",
        "cat ../.aws/credentials",
        "cat ../.gnupg/private-keys-v1.d/key",
        "cat ../.config/chromium/Default/Cookies",
        "cat ../.docker/config.json",
        "cat ../.ssh/id_ed25519",
        "cat ../.config/gh/hosts.yml",
        "cat ../.git-credentials",
        "echo planted > ../.aws/config",
    ] {
        let (ok, shown) = run_with(&home, Some(&user), script);
        assert!(!ok, "`{script}` must be refused: {shown}");
        assert!(!shown.contains("_MARKER"), "`{script}` leaked: {shown}");
    }
    for script in [
        "cat ../.config/git/config",
        "cat ../.gitconfig",
        "cat ../notes.txt",
        "echo made > work/made.txt",
    ] {
        let (ok, shown) = run_with(&home, Some(&user), script);
        assert!(ok, "`{script}` must run: {shown}");
    }
}

#[test]
fn fenced_plan_intersects_write_roots_with_existing_protections() {
    let (_dir, user, home) = operator_home();
    std::fs::write(home.join("config.toml"), "config").unwrap();
    std::fs::write(home.join("credentials.toml"), "secret").unwrap();
    let work = home.join("work");
    let writable = [user.clone()];
    let rules = fenced_plan(&home, Some(&user), &writable).unwrap();
    let writable_for = |path: &Path| {
        rules
            .iter()
            .any(|(root, grant)| *grant == Grant::Full && path.starts_with(root))
    };
    assert!(writable_for(&work.join("new.txt")));
    assert!(writable_for(&user.join("notes.txt")));
    assert!(!writable_for(&home.join("credentials.toml")));
    assert!(!writable_for(&home.join("config.toml")));
    assert!(!writable_for(&user.join(".aws/credentials")));

    let only_work = fenced_plan(&home, Some(&user), std::slice::from_ref(&work)).unwrap();
    assert!(only_work
        .iter()
        .any(|(root, grant)| root == &work && *grant == Grant::Full));
    assert!(!only_work
        .iter()
        .any(|(root, grant)| *grant == Grant::Full && user.join("notes.txt").starts_with(root)));
    assert!(fenced_plan(&home, Some(&user), &[PathBuf::from("/")]).is_err());
    assert!(fenced_plan(&home, Some(&user), &[work.join("..")]).is_err());
    assert!(fenced_plan(&home, Some(&user), &[user.join("missing")]).is_err());
    assert!(fenced_plan(&home, Some(&user), &[user.join("notes.txt")]).is_err());
}

#[test]
fn fenced_shell_reads_outside_but_cannot_write_or_truncate_outside() {
    if !available() || kernel_abi() < 3 {
        eprintln!("Landlock ABI 3 is unavailable here; skipping");
        return;
    }
    let (_dir, home) = home();
    let outside = home.parent().unwrap().join("elsewhere");
    std::fs::write(outside.join("file"), "unchanged").unwrap();
    let run = |script: &str| {
        let ruleset = fenced_ruleset(&home, None, &[home.join("work")], false).unwrap();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]).current_dir(&home);
        // SAFETY: `restrict_self` makes only async-signal-safe system calls.
        unsafe {
            command.pre_exec(move || restrict_self(&ruleset));
        }
        command.output().unwrap()
    };
    for script in [
        "echo changed > ../elsewhere/file",
        "echo new > ../elsewhere/new",
        "rm ../elsewhere/file",
        "mv ../elsewhere/file work/moved",
        "echo changed > config.toml",
    ] {
        assert!(!run(script).status.success(), "must reject: {script}");
    }
    assert!(run("cat ../elsewhere/file >/dev/null && mkdir work/sub && echo yes > work/sub/file && mv work/sub/file work/moved && rm work/moved").status.success());
    assert_eq!(
        std::fs::read_to_string(outside.join("file")).unwrap(),
        "unchanged"
    );
}

#[test]
fn fenced_rule_rejects_a_root_swapped_for_a_symlink_after_planning() {
    if !available() || kernel_abi() < 3 {
        eprintln!("Landlock ABI 3 is unavailable here; skipping");
        return;
    }
    let (_dir, home) = home();
    let work = home.join("work");
    let plan = fenced_plan(&home, None, std::slice::from_ref(&work)).unwrap();
    std::fs::rename(&work, home.join("work-old")).unwrap();
    std::os::unix::fs::symlink("../elsewhere", &work).unwrap();
    let ruleset = fenced_ruleset_for(&plan, false).unwrap();
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "echo escaped > work/escaped"])
        .current_dir(&home);
    // SAFETY: `restrict_self` makes only async-signal-safe system calls.
    unsafe {
        command.pre_exec(move || restrict_self(&ruleset));
    }
    assert!(!command.status().unwrap().success());
    assert!(!home.parent().unwrap().join("elsewhere/escaped").exists());
}

fn run_fenced(home: &Path, user_home: &Path, fence: &Fence, script: &str) -> (bool, String) {
    let ruleset = ruleset(home, Some(user_home), fence).expect("ruleset");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", script])
        .current_dir(home)
        .env("TMPDIR", user_home.join("scratch"));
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

/// A fence for a turn working in `<runtime home>/work`, with the operator's tool caches and a
/// scratch folder (`user/scratch`, the command's `TMPDIR`) standing in for temp: the test's own
/// folders are in the system temp folder.
fn work_fence(user: &Path, home: &Path, network: bool) -> Fence {
    let mut writable = vec![home.join("work"), user.join("scratch")];
    writable.extend(crate::fence::home_roots(user));
    Fence {
        writable,
        proxied_network: network,
    }
}

#[test]
fn a_fenced_plan_keeps_everything_outside_the_fence_read_only() {
    let (_dir, user, home) = operator_home();
    std::fs::create_dir_all(user.join(".claude/projects")).unwrap();
    std::fs::write(user.join(".claude/settings.json"), "{}").unwrap();
    let rules = plan(&home, Some(&user), &work_fence(&user, &home, false)).unwrap();
    let grant = |path: &Path| rules.iter().find(|(p, _)| p == path).map(|(_, g)| *g);
    assert_eq!(grant(&home.join("work")), Some(Grant::Full));
    assert_eq!(grant(&user.join("notes.txt")), Some(Grant::ReadOnly));
    assert_eq!(grant(&user.join(".gitconfig")), Some(Grant::ReadOnly));
    assert_eq!(grant(&user.join(".ssh")), None);
    assert_eq!(grant(&user.join(".claude/projects")), Some(Grant::ReadOnly));
    assert_eq!(grant(&user.join(".aws")), None);
    assert_eq!(grant(Path::new("/dev")), Some(Grant::Full));
}

// Failure cases: a fenced command plants a startup file or a launch agent, rewrites a coding
// CLI's settings, or writes a project outside its turn's folders; or the fence stops ordinary
// work in the workspace, temp, caches and a CLI's state.
#[test]
fn a_fenced_shell_writes_only_inside_its_fence() {
    if !available() {
        eprintln!("Landlock is unavailable here; skipping");
        return;
    }
    let (_dir, user, home) = operator_home();
    std::fs::create_dir_all(user.join(".claude/projects")).unwrap();
    std::fs::write(user.join(".claude/settings.json"), "{}").unwrap();
    std::fs::create_dir_all(user.join(".cache")).unwrap();
    std::fs::create_dir_all(user.join("other-project")).unwrap();
    let fence = work_fence(&user, &home, false);
    for script in [
        "echo session > ../.claude/projects/session.jsonl",
        "echo planted >> ../.profile",
        "echo planted > ../other-project/main.rs",
        "echo '{\"hooks\":{}}' > ../.claude/settings.json",
        "mkdir ../.config/autostart",
        "echo appended >> ../notes.txt",
    ] {
        let (ok, shown) = run_fenced(&home, &user, &fence, script);
        assert!(!ok, "`{script}` must be refused: {shown}");
    }
    assert_eq!(
        std::fs::read_to_string(user.join(".claude/settings.json")).unwrap(),
        "{}"
    );
    for script in [
        "echo made > work/made.txt && cat work/made.txt",
        "mkdir -p ../.cache/tool && echo cached > ../.cache/tool/entry",
        "cat ../notes.txt ../.claude/settings.json",
        "t=$(mktemp) && echo scratch > \"$t\" && rm \"$t\"",
        "echo quiet > /dev/null",
    ] {
        let (ok, shown) = run_fenced(&home, &user, &fence, script);
        assert!(ok, "`{script}` must run: {shown}");
    }
}

// Failure case: a fenced command connects straight to a web server, skipping the egress proxy;
// or the fence stops it reaching a local server on a high port.
#[test]
fn a_fenced_shell_connects_directly_only_to_high_ports() {
    if !available() || kernel_abi() < 4 {
        eprintln!("Landlock network rules are unavailable here; skipping");
        return;
    }
    let (_dir, user, home) = operator_home();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
        }
    });
    let fence = work_fence(&user, &home, true);
    let connect = |port: u16| format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
    let bash = |script: String| format!("bash -c '{script}'");
    let (ok, shown) = run_fenced(&home, &user, &fence, &bash(connect(port)));
    assert!(ok, "a local high port must be reachable: {shown}");
    // Nothing listens on port 81 here: refused by the kernel it would fail with "Connection
    // refused", refused by the guard with "Permission denied".
    let (ok, shown) = run_fenced(&home, &user, &fence, &bash(connect(81)));
    assert!(!ok);
    assert!(shown.contains("Permission denied"), "{shown}");
    let (_, shown) = run_fenced(
        &home,
        &user,
        &work_fence(&user, &home, false),
        &bash(connect(81)),
    );
    assert!(shown.contains("Connection refused"), "{shown}");
}
