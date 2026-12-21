use super::*;

fn home() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("updates")).unwrap();
    std::fs::write(dir.path().join("credentials.toml"), "api_secret = \"s\"\n").unwrap();
    dir
}

#[test]
fn the_profile_allows_everything_but_the_private_runtime_state() {
    let dir = home();
    let real = dir.path().canonicalize().unwrap();
    let real = real.to_str().unwrap();
    let profile = profile(dir.path(), None, &Fence::open()).unwrap();
    assert!(profile.starts_with("(version 1)\n(allow default)\n"));
    for name in RUNTIME_PRIVATE.iter().chain(&SHELL_PRIVATE) {
        assert!(
            profile.contains(&format!(
                "(deny file-read* file-write* network-outbound (subpath \"{real}/{name}\"))"
            )),
            "{name} is not hidden:\n{profile}"
        );
    }
    for name in SHELL_READ_ONLY {
        assert!(profile.contains(&format!("(deny file-write* (subpath \"{real}/{name}\"))")));
    }
    assert!(profile.contains("/data\\.db\"))"), "{profile}");
    assert!(profile.contains(&format!("(deny file-write* (literal \"{real}\"))")));
    assert!(!profile.contains("(literal \"/\")"));
}

#[test]
fn the_browser_sockets_are_hidden_under_the_operators_home() {
    let dir = home();
    let user = tempfile::tempdir().unwrap();
    let profile = profile(dir.path(), Some(user.path()), &Fence::open()).unwrap();
    let user = user.path().canonicalize().unwrap();
    let escaped = regex_escape(user.to_str().unwrap()).unwrap();
    assert!(profile.contains(&format!(
        "(regex #\"^{escaped}/\\.agent-browser/namespaces/rushdino-\")"
    )));
}

#[test]
fn a_home_that_cannot_be_quoted_or_found_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let odd = dir.path().join("a\"b");
    std::fs::create_dir(&odd).unwrap();
    assert!(profile(&odd, None, &Fence::open()).is_err());
    assert!(profile(&dir.path().join("missing"), None, &Fence::open()).is_err());
    assert!(profile(Path::new("/"), None, &Fence::open()).is_err());
}

#[test]
fn regex_metacharacters_are_escaped() {
    assert_eq!(regex_escape("/a.b+c(d)").unwrap(), "/a\\.b\\+c\\(d\\)");
    assert!(regex_escape("a\\b").is_err());
}

/// Runs `script` under the guard of `home` and returns its exit status and output.
#[cfg(target_os = "macos")]
fn guarded(home: &Path, script: &str) -> (bool, String) {
    let profile = profile(home, None, &Fence::open()).unwrap();
    let output = std::process::Command::new(crate::confinement::SANDBOX_EXEC)
        .arg("-p")
        .arg(profile)
        .args(["/bin/sh", "-c", script])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

#[cfg(target_os = "macos")]
#[test]
fn on_macos_a_guarded_shell_cannot_reach_the_secrets_by_any_path() {
    let dir = home();
    let home = dir.path().canonicalize().unwrap();
    std::fs::write(home.join("data.db"), "db").unwrap();
    std::fs::write(home.join("data.db.pre-baseline-1"), "old db").unwrap();
    std::fs::write(home.join("config.toml"), "x = 1\n").unwrap();
    std::fs::write(home.join("notes.md"), "notes").unwrap();
    // The remote port's private key: a bot holding it could pose as the server.
    std::fs::create_dir_all(home.join("tls")).unwrap();
    std::fs::write(home.join("tls/server-key.pem"), "key").unwrap();
    // Server-only ephemeral scratch: in-flight uploads and channel media caches.
    std::fs::create_dir_all(home.join("tmp/uploads")).unwrap();
    std::fs::write(home.join("tmp/uploads/secret.bin"), "part").unwrap();
    // Database migration backups: sensitive copies of `data.db`.
    std::fs::create_dir_all(home.join("backups/db")).unwrap();
    std::fs::write(home.join("backups/db/data.db.pre-migrate-1"), "old db").unwrap();
    let out = tempfile::tempdir().unwrap();
    let out = out.path().canonicalize().unwrap();
    let h = home.display();
    let o = out.display();
    for script in [
        format!("cat {h}/credentials.toml"),
        format!("cat {h}/data.db"),
        format!("cat {h}/data.db.pre-baseline-1"),
        format!("ls {h}/updates"),
        format!("cat {h}/tls/server-key.pem"),
        format!("ls {h}/tls"),
        format!("cat {h}/tmp/uploads/secret.bin"),
        format!("ls {h}/tmp"),
        format!("cat {h}/backups/db/data.db.pre-migrate-1"),
        format!("ls {h}/backups"),
        format!("cp {h}/tls/server-key.pem {o}/key && cat {o}/key"),
        format!("ln {h}/credentials.toml {o}/hard && cat {o}/hard"),
        format!("ln -s {h}/credentials.toml {o}/soft; cat {o}/soft"),
        format!("mv {h} {o}/moved && cat {o}/moved/credentials.toml"),
        format!("echo x >> {h}/config.toml"),
        format!("echo x > {h}/updates/staged"),
    ] {
        let (ok, text) = guarded(&home, &script);
        assert!(!ok, "`{script}` was allowed: {text}");
    }
    for script in [
        format!("cat {h}/config.toml"),
        format!("cat {h}/notes.md"),
        format!("echo hi > {h}/new.md && cat {h}/new.md"),
        format!("ls {h} >/dev/null"),
        format!("echo hi > {o}/elsewhere && cat {o}/elsewhere"),
    ] {
        let (ok, text) = guarded(&home, &script);
        assert!(ok, "`{script}` was refused: {text}");
    }
    assert_eq!(
        std::fs::read_to_string(home.join("credentials.toml")).unwrap(),
        "api_secret = \"s\"\n"
    );
}

#[test]
fn the_operators_credential_stores_are_closed() {
    let dir = home();
    let user = tempfile::tempdir().unwrap();
    let real_user = user.path().canonicalize().unwrap();
    let profile = profile(dir.path(), Some(user.path()), &Fence::open()).unwrap();
    for store in USER_CREDENTIAL_STORES {
        let path = real_user.join(store);
        assert!(
            profile.contains(&format!(
                "(deny file-read* file-write* network-outbound (subpath \"{}\"))",
                path.display()
            )),
            "{store} is not closed:\n{profile}"
        );
    }
    assert!(!profile.contains(".docker"), "{profile}");
}

#[test]
fn dockers_settings_are_closed_only_while_they_hold_a_login() {
    let user = tempfile::tempdir().unwrap();
    let config = user.path().join(DOCKER_CONFIG);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let closed = |text: &str| {
        std::fs::write(&config, text).unwrap();
        credential_stores(user.path()).contains(&config)
    };
    assert!(closed(r#"{"auths":{"ghcr.io":{"auth":"dXNlcjpwYXNz"}}}"#));
    assert!(closed(r#"{"auths":{"r":{"identitytoken":"t"}}}"#));
    assert!(closed("not json"));
    assert!(!closed(
        r#"{"auths":{"ghcr.io":{}},"credsStore":"desktop"}"#
    ));
    assert!(!closed(r#"{"currentContext":"desktop-linux"}"#));
    std::fs::remove_file(&config).unwrap();
    assert!(!credential_stores(user.path()).contains(&config));
}

#[test]
fn a_fence_refuses_writes_outside_its_roots_and_direct_network() {
    let dir = home();
    let user = tempfile::tempdir().unwrap();
    let user_home = user.path().canonicalize().unwrap();
    let fence = Fence {
        writable: vec![dir.path().join("work"), user_home.join(".cache/not-yet")],
        proxied_network: true,
    };
    let profile = profile(dir.path(), Some(user.path()), &fence).unwrap();
    let work = dir.path().canonicalize().unwrap().join("work");
    let deny_all = profile.find("(deny file-write*)\n").expect("writes denied");
    let allow_work = profile
        .find(&format!(
            "(allow file-write* (subpath \"{}\"))",
            work.display()
        ))
        .expect("workspace writable");
    assert!(deny_all < allow_work);
    assert!(profile.contains(&format!(
        "(allow file-write* (subpath \"{}\"))",
        user_home.join(".cache/not-yet").display()
    )));
    assert!(profile.contains("(allow file-write* (subpath \"/dev\"))"));
    let deny_net = profile
        .find("(deny network-outbound)\n")
        .expect("network held");
    assert!(deny_net < profile.find("(remote tcp \"localhost:*\")").unwrap());
    // The CLIs' settings stay read-only after the writable state folders are allowed.
    let settings = profile
        .find(&format!(
            "(deny file-write* (subpath \"{}\"))",
            user_home.join(".claude/settings.json").display()
        ))
        .expect("CLI settings read-only");
    assert!(allow_work < settings);

    let open = super::profile(dir.path(), None, &Fence::open()).unwrap();
    assert!(!open.contains("(deny file-write*)\n"));
    assert!(!open.contains("(deny network-outbound)"));
}

#[test]
fn ssh_agents_and_git_credential_helpers_are_out_of_reach() {
    let dir = tempfile::tempdir().unwrap();
    let profile = profile(dir.path(), None, &Fence::open()).unwrap();
    for rule in [
        r#"(deny network-outbound (regex #"^/private/tmp/com\.apple\.launchd\.[^/]+/Listeners$"))"#,
        r#"(deny network-outbound (regex #"/2BUA8C4S2C\.com\.1password/t/agent\.sock$"))"#,
        r#"(deny process-exec (regex #"/git-credential-[^/]+$"))"#,
    ] {
        assert!(profile.contains(rule), "{rule} missing:\n{profile}");
    }
}

#[test]
fn space_profile_keeps_strict_roots_and_network_policy() {
    let runtime = home();
    let user = tempfile::tempdir().unwrap();
    let root = user.path().canonicalize().unwrap();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    let profile = profile_for_space(
        runtime.path(),
        Some(&root),
        std::slice::from_ref(&work),
        true,
    )
    .unwrap();
    assert!(profile.contains(&format!(
        "(allow file-write* (subpath \"{}\"))",
        work.display()
    )));
    assert!(profile.contains("(allow file-write* (literal \"/dev/null\"))"));
    assert!(!profile.contains("(allow file-write* (subpath \"/dev\"))"));
    assert!(!profile.contains(&format!(
        "(allow file-write* (subpath \"{}\"))",
        root.join(".cache").display()
    )));
    assert!(profile.contains("(deny network-outbound)"));
    assert!(profile_for_space(runtime.path(), None, &[work.join("..")], false).is_err());
    assert!(profile_for_space(runtime.path(), None, &[root.join("missing")], false).is_err());
    assert!(profile_for_space(runtime.path(), None, &[PathBuf::from("/")], false).is_err());
}
