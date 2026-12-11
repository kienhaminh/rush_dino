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
    let profile = profile(dir.path(), None).unwrap();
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
    let profile = profile(dir.path(), Some(user.path())).unwrap();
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
    assert!(profile(&odd, None).is_err());
    assert!(profile(&dir.path().join("missing"), None).is_err());
    assert!(profile(Path::new("/"), None).is_err());
}

#[test]
fn regex_metacharacters_are_escaped() {
    assert_eq!(regex_escape("/a.b+c(d)").unwrap(), "/a\\.b\\+c\\(d\\)");
    assert!(regex_escape("a\\b").is_err());
}

/// Runs `script` under the guard of `home` and returns its exit status and output.
#[cfg(target_os = "macos")]
fn guarded(home: &Path, script: &str) -> (bool, String) {
    let profile = profile(home, None).unwrap();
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
    let profile = profile(dir.path(), Some(user.path())).unwrap();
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
    assert!(!profile.contains(".ssh"), "{profile}");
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
