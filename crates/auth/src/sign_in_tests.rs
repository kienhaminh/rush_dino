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
