use rushdino_common::{config::ProfileSecrets, CredentialsConfig};

use super::{store_refreshed_tokens, Stored};
use crate::oauth_pkce::OAuthTokens;

// How storing a refreshed OAuth token pair can go wrong, written before the code:
// - two refreshes of one profile both store theirs, so the second overwrites the refresh token the
//   first rotated and the next refresh uses a dead token;
// - a profile disconnected while the refresh ran is created again with the new tokens;
// - the refreshed tokens go into a stale copy of the credentials and erase what changed on disk;
// - a concurrent refresh whose access token is missing is adopted as if it had one.
fn oauth_secrets(access: Option<&str>, refresh: &str) -> ProfileSecrets {
    ProfileSecrets {
        api_key: None,
        access_token: access.map(str::to_owned),
        refresh_token: Some(refresh.to_owned()),
        token_expires_at: Some(100),
    }
}

fn tokens(access: &str, refresh: &str) -> OAuthTokens {
    OAuthTokens {
        access_token: access.to_owned(),
        refresh_token: refresh.to_owned(),
        expires_at: 9_999,
    }
}

#[test]
fn a_refresh_that_nobody_raced_is_stored() {
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert("primary".to_owned(), oauth_secrets(Some("old"), "r1"));
    let stored = store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("new", "r2"))
        .expect("stored");
    assert_eq!(stored, Stored::Refreshed);
    let secrets = &credentials.profiles["primary"];
    assert_eq!(secrets.access_token.as_deref(), Some("new"));
    assert_eq!(secrets.refresh_token.as_deref(), Some("r2"));
    assert_eq!(secrets.token_expires_at, Some(9_999));
}

#[test]
fn a_concurrent_refresh_wins_and_is_not_overwritten() {
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "primary".to_owned(),
        oauth_secrets(Some("rotated-access"), "rotated-refresh"),
    );
    let stored =
        store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("late", "late-r"))
            .expect("adopted");
    assert_eq!(stored, Stored::Adopted("rotated-access".to_owned()));
    let secrets = &credentials.profiles["primary"];
    assert_eq!(secrets.access_token.as_deref(), Some("rotated-access"));
    assert_eq!(secrets.refresh_token.as_deref(), Some("rotated-refresh"));
}

#[test]
fn a_profile_disconnected_during_the_refresh_is_not_brought_back() {
    let mut credentials = CredentialsConfig::default();
    let result = store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("new", "r2"));
    assert!(result.is_err());
    assert!(credentials.profiles.is_empty());
}

#[test]
fn a_concurrent_refresh_without_an_access_token_is_an_error() {
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert("primary".to_owned(), oauth_secrets(None, "rotated-refresh"));
    assert!(
        store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("late", "late-r"))
            .is_err()
    );
}

#[test]
fn token_resolution_waits_for_credential_writer_and_reads_its_update() {
    use rushdino_common::config::{lock_config, AuthMethod, Provider, ProviderProfile};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    const CHILD_HOME: &str = "RUSHDINO_AUTH_LOCK_TEST_HOME";
    if let Some(home) = std::env::var_os(CHILD_HOME) {
        let home = std::path::PathBuf::from(home);
        let profile = ProviderProfile {
            id: "primary".into(),
            name: "Primary".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: None,
        };
        let mut credentials = CredentialsConfig::default();
        std::fs::write(home.join("started"), "").unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let result = runtime.block_on(super::valid_access_token(
            &profile,
            &mut credentials,
            &home.join("credentials.toml"),
        ));
        std::fs::write(
            home.join("result"),
            result.unwrap_or_else(|err| err.to_string()),
        )
        .unwrap();
        return;
    }

    let home = std::env::temp_dir().join(format!(
        "rushdino-auth-lock-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let path = home.join("credentials.toml");
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert("primary".into(), oauth_secrets(Some("old"), "r1"));
    credentials.save_to_path(&path).unwrap();
    let lock = lock_config(&home.join("config.toml")).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "sign_in::tests::token_resolution_waits_for_credential_writer_and_reads_its_update",
        ])
        .env(CHILD_HOME, &home)
        .env(
            "RUSHDINO_OPENAI_OAUTH_TOKEN_URL",
            "http://127.0.0.1:1/token",
        )
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !home.join("started").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(home.join("started").exists(), "child did not start");
    std::thread::sleep(Duration::from_millis(300));
    let returned_early = home.join("result").exists();
    credentials
        .profiles
        .get_mut("primary")
        .unwrap()
        .access_token = Some("updated".into());
    credentials
        .profiles
        .get_mut("primary")
        .unwrap()
        .token_expires_at = Some(i64::MAX);
    credentials.save_to_path(&path).unwrap();
    drop(lock);
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("child did not finish");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success());
    let result = std::fs::read_to_string(home.join("result")).unwrap();
    std::fs::remove_dir_all(home).unwrap();
    assert!(
        !returned_early,
        "token resolution bypassed the credential writer lock"
    );
    assert_eq!(result, "updated");
}

#[test]
fn cancelled_caller_still_persists_rotated_tokens() {
    use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
    use std::{
        io::{Read, Write},
        process::Command,
        time::{Duration, Instant},
    };
    const CHILD_HOME: &str = "RUSHDINO_REFRESH_CANCEL_TEST_HOME";
    if let Some(home) = std::env::var_os(CHILD_HOME) {
        let home = std::path::PathBuf::from(home);
        let provider =
            if std::env::var("RUSHDINO_REFRESH_CANCEL_TEST_PROVIDER").unwrap() == "anthropic" {
                Provider::Anthropic
            } else {
                Provider::OpenAI
            };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let profile = ProviderProfile {
                id: "primary".into(),
                name: "Primary".into(),
                provider_kind: provider,
                auth_method: AuthMethod::OAuth,
                base_url: None,
            };
            let path = home.join("credentials.toml");
            let caller = tokio::spawn({
                let profile = profile.clone();
                let path = path.clone();
                async move {
                    super::valid_access_token(&profile, &mut CredentialsConfig::default(), &path)
                        .await
                }
            });
            tokio::time::timeout(Duration::from_secs(5), async {
                while !home.join("provider-received").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            caller.abort();
            assert!(tokio::time::timeout(Duration::from_secs(1), caller)
                .await
                .unwrap()
                .unwrap_err()
                .is_cancelled());
            std::fs::write(home.join("caller-cancelled"), "").unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let saved = CredentialsConfig::load_from_path(&path).unwrap();
                    if saved.profiles["primary"].refresh_token.as_deref() == Some("rotated-refresh")
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("rotation must persist after the caller is cancelled");
            let mut saved = CredentialsConfig::default();
            let access = tokio::time::timeout(
                Duration::from_secs(2),
                super::valid_access_token(&profile, &mut saved, &path),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(access, "rotated-access");
            assert_eq!(
                saved.profiles["primary"].refresh_token.as_deref(),
                Some("rotated-refresh")
            );
            assert!(
                saved.profiles["primary"].token_expires_at.unwrap()
                    > rushdino_common::time::unix_secs() as i64 + 3000
            );
            assert_eq!(
                saved.profiles["other"].api_key.as_deref(),
                Some("unrelated-key")
            );
        });
        return;
    }
    for provider in ["anthropic", "openai"] {
        let home = std::env::temp_dir().join(format!(
            "rushdino-refresh-cancel-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&home).unwrap();
        let mut credentials = CredentialsConfig::default();
        credentials.profiles.insert(
            "primary".into(),
            oauth_secrets(Some("old-access"), "old-refresh"),
        );
        credentials.profiles.insert(
            "other".into(),
            ProfileSecrets {
                api_key: Some("unrelated-key".into()),
                ..Default::default()
            },
        );
        credentials
            .save_to_path(&home.join("credentials.toml"))
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sign_in::tests::cancelled_caller_still_persists_rotated_tokens",
                "--nocapture",
            ])
            .env(CHILD_HOME, &home)
            .env("RUSHDINO_REFRESH_CANCEL_TEST_PROVIDER", provider)
            .env("RUSHDINO_ANTHROPIC_OAUTH_TOKEN_URL", &endpoint)
            .env("RUSHDINO_OPENAI_OAUTH_TOKEN_URL", &endpoint)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            if let Ok((stream, _)) = listener.accept() {
                break stream;
            }
            assert!(Instant::now() < deadline, "refresh request did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let n = stream.read(&mut chunk).unwrap();
            assert_ne!(n, 0);
            request.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&request);
            if let Some(end) = text.find("\r\n\r\n") {
                let length: usize = text[..end]
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap();
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        assert!(String::from_utf8_lossy(&request).contains("old-refresh"));
        std::fs::write(home.join("provider-received"), "").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !home.join("caller-cancelled").exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(home.join("caller-cancelled").exists());
        let body = r#"{"access_token":"rotated-access","refresh_token":"rotated-refresh","expires_in":3600}"#;
        let response=format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
        let _ = stream.write_all(response.as_bytes());
        drop(stream);
        drop(listener);
        let deadline = Instant::now() + Duration::from_secs(7);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("cancelled refresh fixture hung");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        std::fs::remove_dir_all(home).unwrap();
        assert!(
            status.success(),
            "{provider}: cancelled refresh lost its rotated tokens"
        );
    }
}
